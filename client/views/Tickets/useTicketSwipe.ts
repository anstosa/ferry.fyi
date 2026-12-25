import {
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

const PEEK_KEY = "ticket-swipe-peek-v1";
const PEEK_DELAY = 280;
const AXIS_THRESHOLD = 9;
const SWIPE_THRESHOLD = 50;
const MAX_DRAG = 84;
const EDGE_DRAG = 14;
const SLIDE_OUT = 160;
const SLIDE_IN = 200;
const MOTION_GRACE = 40;
const SWAP_GRACE = 180;
const INTERACTIVE =
  'button,a,input,textarea,select,label,summary,[contenteditable]:not([contenteditable="false"]),[role="button"],[role="link"]';
const EDITABLE =
  'input,textarea,select,[contenteditable]:not([contenteditable="false"]),[role="textbox"]';

let peekSeenWithoutStorage = false;
// the post-swipe click can arrive after the keyed viewer has been replaced
let ignoreSwipeClicks = false;
type Direction = "previous" | "next";

interface SwipeOptions {
  enabled: boolean;
  onPrevious?: () => void;
  onNext?: () => void;
  arrivalDirection?: Direction;
}

interface Gesture {
  id: number;
  x: number;
  y: number;
  axis: "pending" | "horizontal" | "vertical";
}

interface Motion {
  animation: Animation;
  timeout?: number;
  outgoing: Direction | null;
}

// keep the versioned hint independent from ticket and account data
const claimPeek = (): boolean => {
  // a blocked browser may still remember this hint for the current app session
  if (peekSeenWithoutStorage) {
    return false;
  }
  try {
    // let a second tab's completed hint win
    if (window.localStorage.getItem(PEEK_KEY) === "1") {
      return false;
    }
    window.localStorage.setItem(PEEK_KEY, "1");
  } catch {
    peekSeenWithoutStorage = true;
  }
  return true;
};

// let vertical scroll win promptly and hold that decision for the gesture
const gestureAxis = (x: number, y: number): Gesture["axis"] => {
  // leave small finger drift available for ordinary taps
  if (Math.max(Math.abs(x), Math.abs(y)) < AXIS_THRESHOLD) {
    return "pending";
  }
  return Math.abs(x) > Math.abs(y) * 1.2 ? "horizontal" : "vertical";
};

// do not turn text selection into a swipe
const hasSelection = (): boolean =>
  window.getSelection()?.isCollapsed === false;

// use the same motion preference for navigation and the introductory hint
const canAnimate = (card: HTMLDivElement | null): card is HTMLDivElement =>
  Boolean(
    card &&
    typeof card.animate === "function" &&
    !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
  );

// return the current direction callback without storing a ticket identity
const getAction = (
  { onNext, onPrevious }: SwipeOptions,
  direction: Direction
) => (direction === "next" ? onNext : onPrevious);

// track one unified pointer stream so touches cannot trigger duplicate events
export const useTicketSwipe = ({
  enabled,
  onPrevious,
  onNext,
  arrivalDirection,
}: SwipeOptions) => {
  const cardRef = useRef<HTMLDivElement>(null);
  const gesture = useRef<Gesture | null>(null);
  const peekTimer = useRef<number | undefined>(undefined);
  const peekAnimation = useRef<Animation | undefined>(undefined);
  const motion = useRef<Motion | null>(null);
  // pin the direction to the parent-selected keyed ticket, including strict mode replay
  const arrival = useRef(arrivalDirection);
  const latest = useRef<SwipeOptions>({ enabled, onPrevious, onNext });
  const dragOffset = useRef(0);
  const [offset, setOffset] = useState(0);
  const [dragging, setDragging] = useState(false);
  const [peek, setPeek] = useState<Direction | null>(null);
  const [navigating, setNavigating] = useState(false);

  // cancel any scheduled or running hint as soon as the user takes control
  const stopPeek = useCallback(() => {
    window.clearTimeout(peekTimer.current);
    peekTimer.current = undefined;
    peekAnimation.current?.cancel();
    peekAnimation.current = undefined;
    setPeek(null);
  }, []);

  // clear the gesture without allowing its synthetic click to activate a control
  const finishGesture = useCallback((horizontal: boolean) => {
    gesture.current = null;
    dragOffset.current = 0;
    setDragging(false);
    setOffset(0);
    // keep suppressing synthetic clicks until the next intentional primary press
    if (horizontal) {
      ignoreSwipeClicks = true;
    }
  }, []);

  // invalidate only this card's animation before cleaning up its browser resources
  const stopMotion = useCallback((updateState = true): void => {
    const active = motion.current;
    motion.current = null;
    // leave no fallback or browser completion able to run on a closed card
    if (active) {
      window.clearTimeout(active.timeout);
      active.animation.onfinish = null;
      active.animation.oncancel = null;
      active.animation.cancel();
    }
    // don't enqueue an update during unmount
    if (updateState) {
      setNavigating(false);
    }
  }, []);

  // give native finish, cancellation and the finite fallback one shared owner
  const playMotion = useCallback(
    (
      card: HTMLDivElement,
      from: string,
      to: string,
      duration: number,
      outgoing: Direction | null,
      onComplete: (active: Motion) => void
    ): boolean => {
      let animation: Animation;
      try {
        animation = card.animate(
          [
            { transform: `translateX(${from})` },
            { transform: `translateX(${to})` },
          ],
          {
            duration,
            easing: "cubic-bezier(0.22, 0.65, 0.32, 1)",
            fill: "both",
          }
        );
      } catch {
        // a browser without a working animation API keeps immediate navigation
        return false;
      }
      const active: Motion = { animation, outgoing };
      motion.current = active;
      setNavigating(true);
      // settle once even if both the browser and the fallback report completion
      const finish = (): void => {
        if (motion.current !== active || active.timeout === undefined) {
          return;
        }
        window.clearTimeout(active.timeout);
        active.timeout = undefined;
        animation.onfinish = null;
        animation.oncancel = null;
        onComplete(active);
      };
      active.timeout = window.setTimeout(finish, duration + MOTION_GRACE);
      animation.onfinish = finish;
      animation.oncancel = finish;
      return true;
    },
    []
  );

  // revalidate navigation against committed props before a delayed callback can run
  useLayoutEffect(() => {
    latest.current = { enabled, onPrevious, onNext };
    const active = motion.current;
    // a disappearing neighbor or an open confirmation invalidates the transition
    if (
      active &&
      (!enabled ||
        (active.outgoing && !getAction(latest.current, active.outgoing)))
    ) {
      stopMotion();
    }
  }, [enabled, onPrevious, onNext, stopMotion]);

  // the next card enters from the opposite edge without rendering two barcodes
  useLayoutEffect(() => {
    const { current: direction } = arrival;
    const card = cardRef.current;
    // a manual or unrelated ticket open has no entrance direction
    if (direction && canAnimate(card)) {
      const from =
        direction === "next" ? "calc(100% + 24px)" : "calc(-100% - 24px)";
      playMotion(card, from, "0px", SLIDE_IN, null, () => stopMotion());
    }
    // never let an old card's cleanup cancel the new card's incoming animation
    return () => stopMotion(false);
  }, [playMotion, stopMotion]);

  // route buttons, arrow keys and swipes through the same bounded callbacks
  const navigate = useCallback(
    (direction: Direction): boolean => {
      const action = getAction(latest.current, direction);
      // do not wrap around or replace the ticket under a confirmation
      if (!latest.current.enabled || !action || motion.current) {
        return false;
      }
      const from = `${dragOffset.current}px`;
      finishGesture(gesture.current?.axis === "horizontal");
      stopPeek();
      claimPeek();
      const card = cardRef.current;
      const to =
        direction === "next" ? "calc(-100% - 24px)" : "calc(100% + 24px)";
      // preserve reduced motion and degrade gracefully if slide setup fails
      if (
        !canAnimate(card) ||
        !playMotion(card, from, to, SLIDE_OUT, direction, (active) => {
          const settled = getAction(latest.current, direction);
          // read the current neighbor after animation instead of replaying a stale closure
          if (!latest.current.enabled || !settled) {
            stopMotion();
            return;
          }
          // if the wallet didn't swap cards, recover the original view and unlock it
          active.timeout = window.setTimeout(() => {
            if (motion.current === active) {
              stopMotion();
            }
          }, SWAP_GRACE);
          settled();
        })
      ) {
        action();
      }
      return true;
    },
    [finishGesture, playMotion, stopMotion, stopPeek]
  );

  const previousDirection = onPrevious ? "previous" : null;
  const peekDirection = onNext ? "next" : previousDirection;

  // show one understated bounce only after a multi-ticket viewer settles
  useEffect(() => {
    // a changing edge must not keep the previous hint visible after cancellation
    stopPeek();
    // keep single-ticket opens from consuming the release hint
    if (!enabled || !peekDirection) {
      return;
    }
    peekTimer.current = window.setTimeout(() => {
      const card = cardRef.current;
      // don't consume the hint if it was interrupted before anything could show
      if (!card || gesture.current || !claimPeek()) {
        return;
      }
      // navigation text remains visible when motion is reduced or unavailable
      if (!canAnimate(card)) {
        return;
      }
      const x = peekDirection === "next" ? -34 : 34;
      const animation = card.animate(
        [0, x, x * 0.64, x * 0.78, 0].map((distance) => ({
          transform: `translateX(${distance}px)`,
        })),
        { duration: 650, easing: "ease-in-out" }
      );
      peekAnimation.current = animation;
      setPeek(peekDirection);
      // only the current animation owns the edge below the ticket
      animation.onfinish = () => {
        if (peekAnimation.current === animation) {
          peekAnimation.current = undefined;
          setPeek(null);
        }
      };
    }, PEEK_DELAY);
    // unmounting or losing the neighbor must also stop late animation callbacks
    return () => {
      window.clearTimeout(peekTimer.current);
      peekAnimation.current?.cancel();
      peekAnimation.current = undefined;
    };
  }, [enabled, peekDirection, stopPeek]);

  // stop a drag or peek when an action makes the viewer temporarily non-navigable
  useEffect(() => {
    // a confirmation may open after keyboard interaction during an active drag
    if (!enabled) {
      finishGesture(gesture.current?.axis === "horizontal");
    }
  }, [enabled, finishGesture]);

  // allow keyboard navigation even when focus started on the wallet card
  useEffect(() => {
    // leave arrow keys alone while a nested confirmation is open
    if (!enabled) {
      return;
    }
    // don't intercept text editing, selection or platform shortcuts
    const handleKeyDown = (event: KeyboardEvent): void => {
      stopPeek();
      if (
        event.defaultPrevented ||
        event.altKey ||
        event.ctrlKey ||
        event.metaKey ||
        event.shiftKey ||
        event.repeat ||
        (event.target instanceof Element && event.target.closest(EDITABLE)) ||
        hasSelection()
      ) {
        return;
      }
      // choose a direction only for the two navigation keys
      if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") {
        return;
      }
      const direction = event.key === "ArrowRight" ? "next" : "previous";
      // preserve normal arrow behavior at the first and last ticket
      if (navigate(direction)) {
        event.preventDefault();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [enabled, navigate, stopPeek]);

  // start only from the card and leave buttons, links and pinch zoom untouched
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>): void => {
    stopPeek();
    const { current } = gesture;
    // a second pointer cancels the sequence rather than navigating during a pinch
    if (current) {
      finishGesture(current.axis === "horizontal");
      return;
    }
    // a secondary press after a canceled pinch is still part of that sequence
    if (event.isPrimary && event.button === 0) {
      ignoreSwipeClicks = false;
    }
    const { target } = event;
    // do not capture starting points outside the card or on interactive content
    if (
      !enabled ||
      motion.current ||
      !event.isPrimary ||
      event.button !== 0 ||
      !(target instanceof Element) ||
      !cardRef.current?.contains(target) ||
      target.closest(INTERACTIVE) ||
      hasSelection()
    ) {
      return;
    }
    gesture.current = {
      id: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      axis: "pending",
    };
  };

  // lock horizontal intent before moving the card or capturing the pointer
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>): void => {
    const { current } = gesture;
    // unrelated pointer movement must not alter the active card
    if (!current || current.id !== event.pointerId) {
      return;
    }
    // a selected ticket number is not a gesture
    if (!enabled || motion.current || hasSelection()) {
      finishGesture(current.axis === "horizontal");
      return;
    }
    const x = event.clientX - current.x;
    const y = event.clientY - current.y;
    // don't let an established vertical scroll become a horizontal swipe
    if (current.axis === "pending") {
      current.axis = gestureAxis(x, y);
      // keep pointer capture local to a recognized horizontal drag
      if (current.axis === "horizontal") {
        try {
          event.currentTarget.setPointerCapture?.(event.pointerId);
        } catch {
          // a browser may have ended the pointer while dispatching this event
          finishGesture(true);
          return;
        }
      }
    }
    // the browser remains responsible for vertical scrolling
    if (current.axis !== "horizontal") {
      return;
    }
    const action = x < 0 ? onNext : onPrevious;
    const distance = Math.min(
      action ? MAX_DRAG : EDGE_DRAG,
      Math.abs(x) * 0.66
    );
    dragOffset.current = Math.sign(x) * distance;
    setDragging(true);
    setOffset(dragOffset.current);
  };

  // settle a short swipe in place and navigate once after a committed gesture
  const onPointerUp = (event: ReactPointerEvent<HTMLDivElement>): void => {
    const { current } = gesture;
    // ignore a pointer that did not start this sequence
    if (!current || current.id !== event.pointerId) {
      return;
    }
    const x = event.clientX - current.x;
    const y = event.clientY - current.y;
    const axis = current.axis === "pending" ? gestureAxis(x, y) : current.axis;
    const horizontal = axis === "horizontal";
    // protect selection and reject a mostly vertical release
    if (
      horizontal &&
      !hasSelection() &&
      Math.abs(x) >= SWIPE_THRESHOLD &&
      Math.abs(x) > Math.abs(y) * 1.2 &&
      navigate(x < 0 ? "next" : "previous")
    ) {
      ignoreSwipeClicks = true;
      return;
    }
    finishGesture(horizontal);
  };

  // release capture state when the browser hands a gesture to scroll or zoom
  const onPointerCancel = (event: ReactPointerEvent<HTMLDivElement>): void => {
    const { current } = gesture;
    // a cancellation for some other finger doesn't own the active swipe
    if (current?.id === event.pointerId) {
      finishGesture(current.axis === "horizontal");
    }
  };

  // transferring the child's implicit touch capture does not cancel the swipe
  const onLostPointerCapture = (
    event: ReactPointerEvent<HTMLDivElement>
  ): void => {
    // only loss from the gesture's own capture target ends a horizontal drag
    if (event.target === event.currentTarget) {
      onPointerCancel(event);
    }
  };

  // suppress only the click produced by the preceding recognized swipe
  const onClickCapture = (event: ReactMouseEvent<HTMLDivElement>): void => {
    stopPeek();
    // preserve keyboard and assistive technology activation
    if (event.detail > 0 && ignoreSwipeClicks) {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  const previousEdge = offset > 0 && onPrevious ? "previous" : null;
  const dragEdge = offset < 0 && onNext ? "next" : previousEdge;
  const reveal = enabled ? (peek ?? dragEdge) : null;

  return {
    cardRef,
    dragging,
    navigate,
    navigating,
    offset,
    reveal,
    handlers: {
      onClickCapture,
      onLostPointerCapture,
      onPointerCancel,
      onPointerDown,
      onPointerMove,
      onPointerUp,
    },
  };
};
