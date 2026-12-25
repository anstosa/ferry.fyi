"use strict";

// preserve the same row lock order as raw receipt retention
const replaceErasure = async (queryInterface, inboxFirst) => {
  const scrubInbox = `
    UPDATE ticket_email_inbox AS i SET
      raw = NULL, import_state = 'erased', pending_slots = 0, settled_at = clock_timestamp()
      WHERE i.mailbox = mailbox_key;
  `;
  const scrubDelivery = `
    UPDATE ticket_email_deliveries AS d
      SET state = 'erased', updated_at = clock_timestamp()
      FROM ticket_email_inbox AS i
      WHERE i.sequence = d.sequence AND i.mailbox = mailbox_key;
  `;
  await queryInterface.sequelize.query(`
    CREATE OR REPLACE FUNCTION ferry_erase_ticket_email_mailbox(mailbox_key text)
    RETURNS void LANGUAGE plpgsql AS $$
    BEGIN
      -- fence mailbox effects before touching owned rows
      UPDATE ticket_email_mailboxes AS m SET
        suppressed = true, address = NULL, subject = NULL,
        generation = generation + 1,
        fence = GREATEST(fence, (SELECT last_value FROM ticket_email_acceptance))
      WHERE m.key = mailbox_key;
      DELETE FROM ticket_email_pending AS p WHERE p.mailbox = mailbox_key;
      DELETE FROM ticket_email_erase_tokens AS t WHERE t.mailbox = mailbox_key;
      ${inboxFirst ? scrubInbox + scrubDelivery : scrubDelivery + scrubInbox}
    END;
    $$;
  `);
};

module.exports = {
  // order mailbox then inbox then customer delivery
  up: async (queryInterface) => replaceErasure(queryInterface, true),

  // restore the previous function when reversing only this migration
  down: async (queryInterface) => replaceErasure(queryInterface, false),
};
