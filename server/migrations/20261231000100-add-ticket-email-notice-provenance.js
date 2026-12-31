"use strict";

module.exports = {
  // add bounded receipt provenance without changing incumbent mail writes
  up: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        ALTER TABLE ticket_email_inbox
          ADD COLUMN notice_pending_sources bigint[],
          ADD CONSTRAINT ticket_email_notice_sources_bound CHECK (
            notice_pending_sources IS NULL OR (
              semantic LIKE '%:forward' AND import_state = 'complete'
              AND cardinality(notice_pending_sources) BETWEEN 1 AND 50
            )
          );

        CREATE FUNCTION ferry_clear_ticket_email_notice_provenance()
        RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          NEW.notice_pending_sources := NULL;
          RETURN NEW;
        END;
        $$;

        -- erase provenance even when a predecessor calls the same erasure function
        CREATE TRIGGER ticket_email_notice_provenance_erase
        BEFORE UPDATE OF import_state ON ticket_email_inbox
        FOR EACH ROW WHEN (NEW.import_state = 'erased' AND NEW.notice_pending_sources IS NOT NULL)
        EXECUTE FUNCTION ferry_clear_ticket_email_notice_provenance();
        `,
        { transaction }
      );
    });
  },

  // allow schema rollback only when no recorded notice intent would be lost
  down: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(
        `
        LOCK TABLE ticket_email_inbox IN ACCESS EXCLUSIVE MODE;
        DO $$
        BEGIN
          -- preserve every retained provenance reference
          IF EXISTS (SELECT 1 FROM ticket_email_inbox WHERE notice_pending_sources IS NOT NULL) THEN
            RAISE EXCEPTION 'cannot remove retained ticket email notice provenance';
          END IF;
        END;
        $$;
        DROP TRIGGER ticket_email_notice_provenance_erase ON ticket_email_inbox;
        DROP FUNCTION ferry_clear_ticket_email_notice_provenance();
        ALTER TABLE ticket_email_inbox DROP COLUMN notice_pending_sources;
        `,
        { transaction }
      );
    });
  },
};
