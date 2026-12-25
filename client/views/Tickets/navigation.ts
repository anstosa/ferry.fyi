import type {
  ReservationAccount,
  TicketStorage,
} from "shared/contracts/tickets";

type ViewerTicket = TicketStorage | ReservationAccount;

export interface TicketNavigation {
  previous?: ViewerTicket;
  next?: ViewerTicket;
  position: number;
  total: number;
}

// follow the rendered wallet order without wrapping or duplicating a code
export const getTicketNavigation = (
  visibleTickets: readonly ViewerTicket[],
  selected: ViewerTicket | null
): TicketNavigation => {
  // a closed viewer has no navigable private item
  if (!selected) {
    return { position: 0, total: 0 };
  }
  const seen = new Set<string>();
  const tickets = visibleTickets.filter((ticket) => {
    const key = `${ticket.type}:${ticket.id}`;
    // overlapping route groups must not expose the same ticket twice
    if (seen.has(key)) {
      return false;
    }
    seen.add(key);
    return true;
  });
  let index = tickets.findIndex(
    (ticket) => ticket.type === selected.type && ticket.id === selected.id
  );
  // retain an opened ticket if a fresh status moves it into the collapsed invalid section
  if (index < 0) {
    tickets.push(selected);
    index = tickets.length - 1;
  }
  return {
    previous: tickets[index - 1],
    next: tickets[index + 1],
    position: index + 1,
    total: tickets.length,
  };
};
