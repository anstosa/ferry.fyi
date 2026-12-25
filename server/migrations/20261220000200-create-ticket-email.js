"use strict";

module.exports = {
  // install bounded mail custody tables and erasure fence
  up: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(`
        CREATE SEQUENCE ticket_email_acceptance;
        CREATE TABLE ticket_email_mailboxes (
          key text PRIMARY KEY,
          address text,
          subject text,
          generation bigint NOT NULL DEFAULT 1,
          fence bigint NOT NULL DEFAULT 0,
          suppressed boolean NOT NULL DEFAULT false,
          claim_after timestamptz NOT NULL DEFAULT now(),
          CHECK (NOT suppressed OR address IS NULL)
        );
        CREATE INDEX ticket_email_subject_idx ON ticket_email_mailboxes(subject);
        CREATE INDEX ticket_email_claim_idx ON ticket_email_mailboxes(claim_after, key)
          WHERE NOT suppressed;
        CREATE TABLE ticket_email_reservations (
          sequence bigint PRIMARY KEY DEFAULT nextval('ticket_email_acceptance'),
          bytes integer NOT NULL CHECK (bytes BETWEEN 1 AND 20971520),
          expires_at timestamptz NOT NULL
        );
        CREATE TABLE ticket_email_inbox (
          sequence bigint PRIMARY KEY,
          mailbox text NOT NULL REFERENCES ticket_email_mailboxes(key),
          generation bigint NOT NULL,
          semantic text NOT NULL UNIQUE,
          raw bytea,
          accepted_at timestamptz NOT NULL DEFAULT clock_timestamp(),
          settled_at timestamptz,
          next_at timestamptz NOT NULL DEFAULT clock_timestamp(),
          attempts integer NOT NULL DEFAULT 0,
          import_state text NOT NULL DEFAULT 'queued'
            CHECK (import_state IN ('queued','processing','complete','partial','unsupported','erased','import_unresolved_expired')),
          pending_slots integer NOT NULL DEFAULT 1000
            CHECK (pending_slots BETWEEN 0 AND 1000)
        );
        CREATE INDEX ticket_email_inbox_work_idx ON ticket_email_inbox(next_at, sequence)
          WHERE import_state IN ('queued','processing') AND raw IS NOT NULL;
        CREATE TABLE ticket_email_pending (
          mailbox text NOT NULL REFERENCES ticket_email_mailboxes(key),
          generation bigint NOT NULL,
          code text NOT NULL,
          source bigint NOT NULL REFERENCES ticket_email_inbox(sequence),
          PRIMARY KEY (mailbox, generation, code)
        );
        CREATE TABLE ticket_email_deliveries (
          sequence bigint PRIMARY KEY REFERENCES ticket_email_inbox(sequence),
          state text NOT NULL DEFAULT 'pending'
            CHECK (state IN ('pending','prepared','send_started','accepted','delivered','failed','unknown','erased','delivery_unresolved_expired')),
          attempt text UNIQUE,
          provider_id text,
          next_at timestamptz NOT NULL DEFAULT clock_timestamp(),
          attempts integer NOT NULL DEFAULT 0,
          updated_at timestamptz NOT NULL DEFAULT clock_timestamp()
        );
        CREATE INDEX ticket_email_delivery_work_idx ON ticket_email_deliveries(next_at, sequence)
          WHERE state IN ('pending','prepared','send_started');
        CREATE TABLE ticket_email_erase_tokens (
          digest text PRIMARY KEY,
          mailbox text NOT NULL REFERENCES ticket_email_mailboxes(key),
          expires_at timestamptz NOT NULL
        );
        CREATE TABLE ticket_email_events (
          id text PRIMARY KEY,
          recorded_at timestamptz NOT NULL DEFAULT clock_timestamp()
        );

        CREATE FUNCTION ferry_erase_ticket_email_mailbox(mailbox_key text)
        RETURNS void LANGUAGE plpgsql AS $$
        BEGIN
          -- serialize erase with classification and effect authorization
          UPDATE ticket_email_mailboxes AS m SET
            suppressed = true, address = NULL, subject = NULL,
            generation = generation + 1,
            fence = GREATEST(fence, (SELECT last_value FROM ticket_email_acceptance))
          WHERE m.key = mailbox_key;
          DELETE FROM ticket_email_pending AS p WHERE p.mailbox = mailbox_key;
          DELETE FROM ticket_email_erase_tokens AS t WHERE t.mailbox = mailbox_key;
          UPDATE ticket_email_deliveries AS d
            SET state = 'erased', updated_at = clock_timestamp()
            FROM ticket_email_inbox AS i
            WHERE i.sequence = d.sequence AND i.mailbox = mailbox_key;
          UPDATE ticket_email_inbox AS i SET
            raw = NULL, import_state = 'erased', pending_slots = 0, settled_at = clock_timestamp()
            WHERE i.mailbox = mailbox_key;
        END;
        $$;

        CREATE FUNCTION ferry_erase_ticket_email_subject(subject_id text)
        RETURNS void LANGUAGE plpgsql AS $$
        DECLARE mailbox_key text;
        BEGIN
          -- stable lock order under the caller's subject deletion fence
          FOR mailbox_key IN
            SELECT m.key FROM ticket_email_mailboxes AS m
            WHERE m.subject = subject_id ORDER BY m.key FOR UPDATE
          LOOP
            PERFORM ferry_erase_ticket_email_mailbox(mailbox_key);
          END LOOP;
        END;
        $$;

        CREATE FUNCTION ferry_erase_ticket_email_on_settings_delete()
        RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          -- erase bound mail as part of the existing deletion transaction
          PERFORM ferry_erase_ticket_email_subject(OLD.subject);
          RETURN OLD;
        END;
        $$;
        CREATE TRIGGER ticket_email_account_erase
          BEFORE DELETE ON "UserSettings" FOR EACH ROW
          EXECUTE FUNCTION ferry_erase_ticket_email_on_settings_delete();
      `, { transaction });
    });
  },

  // remove mail custody independently of wallet settings
  down: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(`
        DROP TRIGGER ticket_email_account_erase ON "UserSettings";
        DROP FUNCTION ferry_erase_ticket_email_on_settings_delete();
        DROP FUNCTION ferry_erase_ticket_email_subject(text);
        DROP FUNCTION ferry_erase_ticket_email_mailbox(text);
        DROP TABLE ticket_email_erase_tokens, ticket_email_events, ticket_email_deliveries, ticket_email_pending,
          ticket_email_inbox, ticket_email_reservations, ticket_email_mailboxes;
        DROP SEQUENCE ticket_email_acceptance;
      `, { transaction });
    });
  },
};
