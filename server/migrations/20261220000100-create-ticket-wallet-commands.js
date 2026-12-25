"use strict";

// keep command receipts and tombstones scoped to the settings owner
const createWallet = `
CREATE TABLE "TicketWalletOperations" (
  subject varchar(255) NOT NULL REFERENCES "UserSettings"(subject) ON DELETE CASCADE,
  operation_id text NOT NULL,
  fingerprint bytea NOT NULL,
  PRIMARY KEY (subject, operation_id)
);
CREATE TABLE "TicketWalletTombstones" (
  subject varchar(255) NOT NULL REFERENCES "UserSettings"(subject) ON DELETE CASCADE,
  code text NOT NULL,
  PRIMARY KEY (subject, code)
);

CREATE FUNCTION ferry_guard_ticket_wallet() RETURNS trigger LANGUAGE plpgsql AS $guard$
DECLARE
  write_intent text := current_setting('ferry.ticket_wallet_write', true);
  next_metadata jsonb;
BEGIN
  -- the wallet command alone may write both ticket fields
  IF write_intent = 'command' THEN
    RETURN NEW;
  END IF;

  next_metadata := COALESCE(NEW."appMetadata", '{}'::jsonb) - 'emailImportedTickets';
  -- ignore stale ticket projections from unrelated settings writers
  IF write_intent IS DISTINCT FROM 'legacy' THEN
    next_metadata := next_metadata - 'tickets';
    IF OLD."appMetadata" ? 'tickets' THEN
      next_metadata := jsonb_set(next_metadata, '{tickets}', OLD."appMetadata"->'tickets');
    END IF;
  -- old array edits cannot distinguish missing imports from intended deletes
  ELSIF OLD."appMetadata" ? 'emailImportedTickets'
    AND COALESCE(next_metadata->'tickets', '[]'::jsonb)
        IS DISTINCT FROM COALESCE(OLD."appMetadata"->'tickets', '[]'::jsonb) THEN
    RAISE EXCEPTION USING ERRCODE = 'PT409', MESSAGE = 'ticket_wallet_changed';
  END IF;

  -- preserve provenance including the empty protected marker
  IF OLD."appMetadata" ? 'emailImportedTickets' THEN
    next_metadata := jsonb_set(next_metadata, '{emailImportedTickets}',
      OLD."appMetadata"->'emailImportedTickets');
  END IF;
  NEW."appMetadata" := next_metadata;
  RETURN NEW;
END;
$guard$;

CREATE TRIGGER ferry_ticket_wallet_guard BEFORE UPDATE OF "appMetadata" ON "UserSettings"
FOR EACH ROW EXECUTE FUNCTION ferry_guard_ticket_wallet();

CREATE FUNCTION ferry_mutate_ticket_wallet(
  p_subject text, p_operation_id text, p_action text, p_codes text[],
  p_remove_lookup_id text DEFAULT NULL
) RETURNS text[] LANGUAGE plpgsql AS $wallet$
DECLARE
  current_metadata jsonb;
  current_codes text[];
  imported_codes text[];
  removed boolean;
  protected_wallet boolean;
  request_fingerprint bytea;
  prior_fingerprint bytea;
  previous_intent text;
BEGIN
  -- admit bounded closed command shapes
  IF p_subject IS NULL OR length(p_subject) NOT BETWEEN 1 AND 255
    OR p_operation_id IS NULL OR p_operation_id !~ '^[a-zA-Z0-9._:-]{1,96}$'
    OR p_action IS NULL OR p_action NOT IN ('add','remove','import')
    OR p_codes IS NULL OR cardinality(p_codes) NOT BETWEEN 1 AND 1000
    OR (p_action <> 'import' AND cardinality(p_codes) <> 1)
    OR EXISTS (SELECT 1 FROM unnest(p_codes) AS code
      WHERE code IS NULL OR octet_length(code) NOT BETWEEN 1 AND 2048
        OR code ~ '[[:cntrl:]]' OR btrim(code) <> code
        OR (p_action = 'import' AND code !~ '^[0-9]{12,64}$'))
    OR (p_remove_lookup_id IS NOT NULL AND
      (p_action <> 'remove' OR octet_length(p_remove_lookup_id) NOT BETWEEN 1 AND 2048))
  THEN
    RAISE EXCEPTION USING ERRCODE = 'PT400', MESSAGE = 'invalid_ticket_wallet_command';
  END IF;

  -- serialize all wallet writers on the canonical settings row
  INSERT INTO "UserSettings" (subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
    VALUES (p_subject,'{}','[]',now(),now()) ON CONFLICT (subject) DO NOTHING;
  SELECT "appMetadata" INTO STRICT current_metadata FROM "UserSettings"
    WHERE subject=p_subject FOR UPDATE;

  -- record a compact receipt without duplicating private ticket strings
  request_fingerprint := sha256(convert_to(jsonb_build_array(
    p_action, p_codes, p_remove_lookup_id)::text,'UTF8'));
  SELECT fingerprint INTO prior_fingerprint FROM "TicketWalletOperations"
    WHERE subject=p_subject AND operation_id=p_operation_id;
  current_codes := ARRAY(SELECT jsonb_array_elements_text(
    CASE WHEN jsonb_typeof(current_metadata->'tickets')='array'
      THEN current_metadata->'tickets' ELSE '[]'::jsonb END));
  -- a replay is a no-op even after later manual removal
  IF prior_fingerprint IS NOT NULL THEN
    IF request_fingerprint <> prior_fingerprint THEN
      RAISE EXCEPTION USING ERRCODE = 'PT409', MESSAGE = 'ticket_wallet_operation_conflict';
    END IF;
    RETURN current_codes;
  END IF;

  protected_wallet := current_metadata ? 'emailImportedTickets' OR p_action='import';
  imported_codes := ARRAY(SELECT jsonb_array_elements_text(
    CASE WHEN jsonb_typeof(current_metadata->'emailImportedTickets')='array'
      THEN current_metadata->'emailImportedTickets' ELSE '[]'::jsonb END));

  -- explicit removal fences delayed receipt delivery
  IF p_action='remove' THEN
    INSERT INTO "TicketWalletTombstones" VALUES (p_subject,p_codes[1])
      ON CONFLICT DO NOTHING;
    removed := p_codes[1] = ANY(current_codes);
    current_codes := array_remove(current_codes,p_codes[1]);
    imported_codes := array_remove(imported_codes,p_codes[1]);
    -- prune only a cache row justified by a committed wallet removal
    IF removed AND p_remove_lookup_id IS NOT NULL THEN
      DELETE FROM "UserTickets" WHERE subject=p_subject AND "ticketId"=p_remove_lookup_id;
    END IF;
  -- a manual re-add may explicitly clear a prior tombstone
  ELSIF p_action='add' THEN
    DELETE FROM "TicketWalletTombstones" WHERE subject=p_subject AND code=p_codes[1];
    IF NOT p_codes[1] = ANY(current_codes) THEN
      current_codes := array_append(current_codes,p_codes[1]);
    END IF;
  ELSE
    -- preserve order while deduplicating only new material
    WITH candidates AS (
      SELECT candidate.code, min(candidate.position) AS position
      FROM unnest(p_codes) WITH ORDINALITY AS candidate(code,position)
      WHERE NOT EXISTS (SELECT 1 FROM "TicketWalletTombstones" AS tombstone
        WHERE tombstone.subject=p_subject AND tombstone.code=candidate.code)
      GROUP BY candidate.code
    )
    SELECT current_codes || COALESCE(array_agg(code ORDER BY position)
      FILTER (WHERE NOT code = ANY(current_codes)), ARRAY[]::text[]),
      imported_codes || COALESCE(array_agg(code ORDER BY position)
      FILTER (WHERE NOT code = ANY(imported_codes)), ARRAY[]::text[])
    INTO current_codes, imported_codes FROM candidates;
  END IF;

  current_metadata := jsonb_set(current_metadata, '{tickets}',to_jsonb(current_codes));
  -- an empty imported array still protects the wallet after removal
  IF protected_wallet THEN
    current_metadata := jsonb_set(current_metadata,'{emailImportedTickets}',to_jsonb(imported_codes));
  END IF;

  previous_intent := current_setting('ferry.ticket_wallet_write',true);
  PERFORM set_config('ferry.ticket_wallet_write','command',true);
  UPDATE "UserSettings" SET "appMetadata"=current_metadata,"updatedAt"=now()
    WHERE subject=p_subject;
  PERFORM set_config('ferry.ticket_wallet_write',COALESCE(previous_intent,''),true);
  INSERT INTO "TicketWalletOperations" VALUES (p_subject,p_operation_id,request_fingerprint);
  RETURN current_codes;
END;
$wallet$;
`;

module.exports = {
  // install the complete boundary atomically
  up: async (queryInterface) => {
    await queryInterface.sequelize.transaction(async (transaction) => {
      await queryInterface.sequelize.query(createWallet, { transaction });
    });
  },
  // do not roll back live wallet protection
  down: async () => {
    throw new Error("Ticket wallet migration is forward-only");
  },
};
