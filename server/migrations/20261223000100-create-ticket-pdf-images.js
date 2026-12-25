"use strict";

// retain the mailbox, inbox, and delivery lock order used by retention
const replaceErasure = (queryInterface, transaction, images) =>
  queryInterface.sequelize.query(
    `
    CREATE OR REPLACE FUNCTION ferry_erase_ticket_email_mailbox(mailbox_key text)
    RETURNS void LANGUAGE plpgsql AS $$
    BEGIN
      -- fence new mailbox work before removing dependent custody
      UPDATE ticket_email_mailboxes AS m SET
        suppressed = true, address = NULL, subject = NULL,
        generation = generation + 1,
        fence = GREATEST(fence, (SELECT last_value FROM ticket_email_acceptance))
      WHERE m.key = mailbox_key;
      DELETE FROM ticket_email_pending AS p WHERE p.mailbox = mailbox_key;
      DELETE FROM ticket_email_erase_tokens AS t WHERE t.mailbox = mailbox_key;
      UPDATE ticket_email_inbox AS i SET
        raw = NULL, import_state = 'erased', pending_slots = 0,
        settled_at = clock_timestamp()${images ? ", pdf_image_hold = false" : ""}
        WHERE i.mailbox = mailbox_key;
      UPDATE ticket_email_deliveries AS d
        SET state = 'erased', updated_at = clock_timestamp()
        FROM ticket_email_inbox AS i
        WHERE i.sequence = d.sequence AND i.mailbox = mailbox_key;
      ${images ? "DELETE FROM ticket_pdf_documents AS p WHERE p.mailbox = mailbox_key;" : ""}
    END;
    $$;
  `,
    { transaction }
  );

module.exports = {
  // keep schema and canonical erasure atomic
  up: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        ALTER TABLE ticket_email_inbox
          ADD COLUMN pdf_image_hold boolean NOT NULL DEFAULT false,
          ADD CONSTRAINT ticket_email_pdf_source UNIQUE (sequence, mailbox, generation),
          ADD CONSTRAINT ticket_email_pdf_hold_active CHECK
            (NOT pdf_image_hold OR (raw IS NOT NULL AND import_state IN ('queued', 'processing')));
        CREATE INDEX ticket_email_pdf_hold_idx ON ticket_email_inbox(mailbox)
          WHERE pdf_image_hold;

        CREATE TABLE ticket_pdf_documents (
          id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
          source text NOT NULL,
          subject varchar(255) REFERENCES "UserSettings"(subject) ON DELETE CASCADE,
          mailbox text,
          generation bigint,
          inbox_sequence bigint,
          source_digest bytea NOT NULL CHECK (octet_length(source_digest) = 32),
          page_count integer NOT NULL CHECK (page_count BETWEEN 1 AND 12),
          total_bytes integer NOT NULL CHECK (total_bytes BETWEEN 1 AND 12582912),
          created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
          CONSTRAINT ticket_pdf_owner CHECK (
            (source = 'manual' AND subject IS NOT NULL AND mailbox IS NULL
              AND generation IS NULL AND inbox_sequence IS NULL)
            OR
            (source IN ('direct', 'forwarded') AND mailbox IS NOT NULL
              AND generation IS NOT NULL AND generation > 0 AND inbox_sequence IS NOT NULL)
          ),
          FOREIGN KEY (inbox_sequence, mailbox, generation)
            REFERENCES ticket_email_inbox(sequence, mailbox, generation) MATCH FULL
        );
        CREATE UNIQUE INDEX ticket_pdf_manual_digest_idx ON ticket_pdf_documents(subject, source_digest)
          WHERE source = 'manual';
        CREATE UNIQUE INDEX ticket_pdf_mail_digest_idx ON ticket_pdf_documents(mailbox, generation, source_digest)
          WHERE mailbox IS NOT NULL;
        CREATE INDEX ticket_pdf_subject_idx ON ticket_pdf_documents(subject);
        CREATE INDEX ticket_pdf_mail_pending_idx ON ticket_pdf_documents(mailbox, generation, created_at, id)
          WHERE subject IS NULL;
        CREATE INDEX ticket_pdf_inbox_idx ON ticket_pdf_documents(inbox_sequence);

        CREATE TABLE ticket_pdf_pages (
          document_id uuid NOT NULL REFERENCES ticket_pdf_documents(id) ON DELETE CASCADE,
          ordinal integer NOT NULL CHECK (ordinal BETWEEN 1 AND 12),
          width integer NOT NULL CHECK (width BETWEEN 1 AND 2200),
          height integer NOT NULL CHECK (height BETWEEN 1 AND 2200),
          mime_type text NOT NULL DEFAULT 'image/png' CHECK (mime_type = 'image/png'),
          png bytea NOT NULL CHECK (octet_length(png) BETWEEN 1 AND 2097152),
          CHECK (width::bigint * height <= 4000000),
          PRIMARY KEY (document_id, ordinal)
        );
      `,
        { transaction }
      );
      await replaceErasure(queryInterface, transaction, true);
    });
  },

  // refuse rollback that would drop committed images or accepted work
  down: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        LOCK TABLE ticket_email_inbox, ticket_pdf_documents, ticket_pdf_pages IN ACCESS EXCLUSIVE MODE;
        DO $$
        BEGIN
          -- only disposable empty image custody can be unwound
          IF EXISTS (SELECT 1 FROM ticket_pdf_documents)
             OR EXISTS (SELECT 1 FROM ticket_email_inbox WHERE pdf_image_hold)
          THEN
            RAISE EXCEPTION 'cannot remove active ticket image custody';
          END IF;
        END;
        $$;
      `,
        { transaction }
      );
      await replaceErasure(queryInterface, transaction, false);
      await queryInterface.sequelize.query(
        `
        DROP TABLE ticket_pdf_pages, ticket_pdf_documents;
        DROP INDEX ticket_email_pdf_hold_idx;
        ALTER TABLE ticket_email_inbox
          DROP CONSTRAINT ticket_email_pdf_hold_active,
          DROP CONSTRAINT ticket_email_pdf_source,
          DROP COLUMN pdf_image_hold;
      `,
        { transaction }
      );
    });
  },
};
