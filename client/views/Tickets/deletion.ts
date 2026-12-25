// commit account removal before clearing the device copy and overlay
export const commitTicketRemoval = async ({
  closeOverlay,
  removeLocal,
  removeSaved,
}: {
  closeOverlay: () => Promise<void>;
  removeLocal: () => void;
  removeSaved?: () => Promise<void>;
}): Promise<void> => {
  await removeSaved?.();
  removeLocal();
  await closeOverlay();
};
