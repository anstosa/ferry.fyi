export const TICKET_EMAIL_ERASE_PATH = "/ticket-email-erase";
const LEGACY_PATH = "/tickets";
const TOKEN_KEY = "erase-email-tickets";
const TOKEN_LIFETIME = 5 * 60_000;

// identify sensitive fragment fields even when the capability is malformed
const isCapabilityField = (value: string): boolean =>
  new URLSearchParams(value).has(TOKEN_KEY);

// remove capability material before urls enter diagnostics or auth state
export const stripTicketEmailCapability = (value: string): string => {
  const boundary = value.indexOf("#");
  // preserve ordinary urls and anchors
  if (boundary < 0) {
    return value;
  }
  const fields = value.slice(boundary + 1).split("&");
  // keep unrelated fragment fields
  const retained = fields.filter((field) => !isCapabilityField(field));
  // avoid changing strings without a sensitive field
  if (retained.length === fields.length) {
    return value;
  }
  return `${value.slice(0, boundary)}${retained.length ? `#${retained.join("&")}` : ""}`;
};

// classify only the dedicated page or a legacy tickets capability link
const capabilityFrom = (url: URL): { token: string | null } | null => {
  // never turn unrelated pages into erasure views
  if (
    url.pathname !== TICKET_EMAIL_ERASE_PATH &&
    (url.pathname !== LEGACY_PATH ||
      stripTicketEmailCapability(url.href) === url.href)
  ) {
    return null;
  }
  const token = /^#erase-email-tickets=([a-f0-9]{64})$/u.exec(url.hash)?.[1];
  return { token: token ?? null };
};

// retain only router position, never app state from a capability navigation
const historyPosition = (state: unknown): { idx: number } | null => {
  const index = (state as { idx?: unknown } | null)?.idx;
  return typeof index === "number" && Number.isSafeInteger(index)
    ? { idx: index }
    : null;
};

// render the capability confirmation without starting the authenticated app
const showConfirmation = (
  win: Window,
  initialToken: string | null
): (() => void) => {
  const doc = win.document;
  const app = doc.getElementById("root");
  const shell = doc.createElement("main");
  shell.className = "mx-auto max-w-xl p-6";
  shell.setAttribute("aria-labelledby", "ticket-email-erase-title");
  const heading = doc.createElement("h1");
  heading.id = "ticket-email-erase-title";
  heading.className = "text-2xl font-extrabold";
  heading.textContent = "Delete retained email tickets";
  const message = doc.createElement("p");
  message.className = "mt-3";
  const button = doc.createElement("button");
  button.type = "button";
  button.className = "button button-secondary mt-4";
  button.textContent = "Delete retained email tickets";
  const status = doc.createElement("p");
  status.className = "mt-3";
  status.setAttribute("role", "status");
  const back = doc.createElement("a");
  back.className = "mt-4 block underline";
  back.href = "/";
  back.textContent = "Return to Ferry FYI";
  const previouslyHidden = app?.hidden ?? false;
  const previousDisplay = app?.style.display ?? "";
  // suppress any previously mounted app on a same-document navigation
  if (app) {
    app.hidden = true;
    app.style.display = "none";
  }
  let capability = initialToken;
  message.textContent = capability
    ? "This removes retained email ticket data associated with this link. It does not cancel your purchase or recall an email. Opening this page does not delete anything."
    : "This link is missing or invalid. Open a new erasure link from your email.";
  shell.append(heading, message);
  // mount no actionable control for an invalid or missing capability
  if (capability !== null) {
    shell.append(button);
  }
  shell.append(status, back);
  doc.body.append(shell);
  let active = true;

  // expire the capability in memory without persisting it
  const expire = (): void => {
    capability = null;
    button.remove();
  };
  const expiry = win.setTimeout(expire, TOKEN_LIFETIME);

  // redeem only on an explicit button click
  button.onclick = async () => {
    // refuse expired or duplicate submissions
    if (!capability || button.disabled) {
      return;
    }
    button.disabled = true;
    status.textContent = "";
    try {
      const response = await win.fetch("/api/integrations/ticket-email/erase", {
        method: "POST",
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({ token: capability }).toString(),
        credentials: "omit",
        cache: "no-store",
        redirect: "error",
        referrerPolicy: "no-referrer",
      });
      // ignore results after navigation away from the confirmation
      if (!active) {
        return;
      }
      // accept only the non-disclosing response
      if (response.status !== 204) {
        throw new Error("Erasure unavailable");
      }
      expire();
      status.textContent =
        "The request was processed. If this link was valid and unexpired, its retained tickets were removed.";
    } catch {
      // disclose no subject, document or provider details
      if (active) {
        status.textContent =
          "The request could not be completed. Try again later.";
      }
    } finally {
      button.removeAttribute("disabled");
    }
  };

  // dispose the capability and remove its transient view
  return () => {
    active = false;
    expire();
    win.clearTimeout(expiry);
    shell.remove();
    // restore regular navigation when leaving a same-document confirmation
    if (app) {
      app.hidden = previouslyHidden;
      app.style.display = previousDisplay;
    }
  };
};

// scrub before router, auth, diagnostics or worker initialization
export const installTicketEmailErase = (
  win: Window
): {
  isolated: boolean;
  cleanup: () => void;
} => {
  const { history } = win;
  const pushState = history.pushState.bind(history);
  const replaceState = history.replaceState.bind(history);
  let dismiss: (() => void) | undefined;

  // keep capability data only in the dedicated lane closure
  const open = ({ token }: { token: string | null }): void => {
    dismiss?.();
    const robots = win.document.querySelector('meta[name="robots"]');
    robots?.setAttribute("content", "noindex,nofollow");
    dismiss = showConfirmation(win, token);
  };

  // capture browser-native fragment and back/forward navigation before router listeners
  const capture = (): boolean => {
    const url = new URL(win.location.href);
    // hashchange may follow popstate for the same already-scrubbed navigation
    if (
      dismiss &&
      url.pathname === TICKET_EMAIL_ERASE_PATH &&
      !url.hash &&
      !url.search
    ) {
      return true;
    }
    const capability = capabilityFrom(url);
    // stop privately on dedicated or legacy capability urls
    if (capability) {
      replaceState(historyPosition(history.state), "", TICKET_EMAIL_ERASE_PATH);
      open(capability);
      return true;
    }
    dismiss?.();
    dismiss = undefined;
    return false;
  };
  const isolated = capture();

  // filter history writes before they can expose a raw capability to SPA listeners
  const intercept =
    (write: History["pushState"]): History["pushState"] =>
    (state, unused, url) => {
      const target =
        url === undefined || url === null
          ? null
          : new URL(url, win.location.href);
      const capability =
        target?.origin === win.location.origin ? capabilityFrom(target) : null;
      // keep router bookkeeping for normal history writes
      if (!capability) {
        write(state, unused, url);
        dismiss?.();
        dismiss = undefined;
        return;
      }
      write(historyPosition(state), unused, TICKET_EMAIL_ERASE_PATH);
      open(capability);
    };

  // never retain a capability in a bfcache entry
  const clear = (): void => {
    dismiss?.();
    dismiss = undefined;
  };
  history.pushState = intercept(pushState);
  history.replaceState = intercept(replaceState);
  win.addEventListener("hashchange", capture, true);
  win.addEventListener("popstate", capture, true);
  win.addEventListener("pagehide", clear);
  return {
    isolated,
    // restore the host window when the bootstrap is removed by a test
    cleanup: () => {
      clear();
      history.pushState = pushState;
      history.replaceState = replaceState;
      win.removeEventListener("hashchange", capture, true);
      win.removeEventListener("popstate", capture, true);
      win.removeEventListener("pagehide", clear);
    },
  };
};
