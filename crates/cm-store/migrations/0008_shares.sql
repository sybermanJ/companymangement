-- Phase 7: external collaboration short links.
-- Global code -> tenant routing (no sensitive data, same pattern as git_hook_route)
-- plus RLS-protected share_link and share_access_log tables.
-- Existing attribution columns (uploaded_by, submitted_by, actor_id) stay NOT NULL
-- and record the accountable internal link creator on external actions, while
-- share_link_id + external_actor capture full external provenance without breaking
-- existing joins or adding storage overhead to internal rows.

CREATE TABLE share_route (
    code      text PRIMARY KEY,
    tenant_id uuid NOT NULL REFERENCES tenant (id) ON DELETE CASCADE
);

CREATE TABLE share_link (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    code          text NOT NULL UNIQUE,
    target_kind   text NOT NULL CHECK (target_kind IN ('project', 'work_item')),
    target_id     uuid NOT NULL,
    auth_mode     text NOT NULL CHECK (auth_mode IN ('none', 'pin', 'login')),
    pin_hash      text,
    scope         text NOT NULL CHECK (scope IN ('read', 'deliver', 'accept')),
    title         text NOT NULL DEFAULT '',
    external_note text NOT NULL DEFAULT '',
    max_files     int NOT NULL DEFAULT 20 CHECK (max_files BETWEEN 0 AND 200),
    max_bytes     bigint NOT NULL DEFAULT 209715200 CHECK (max_bytes >= 0),
    expires_at    timestamptz NOT NULL,
    revoked_at    timestamptz,
    revoked_by    uuid REFERENCES app_user (id),
    access_count  bigint NOT NULL DEFAULT 0,
    last_access_at timestamptz,
    spread_alerted boolean NOT NULL DEFAULT false,
    created_by    uuid NOT NULL REFERENCES app_user (id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    CHECK (target_kind <> 'project' OR scope = 'read'),
    CHECK (auth_mode <> 'pin' OR pin_hash IS NOT NULL)
);
CREATE INDEX share_link_target ON share_link (tenant_id, target_kind, target_id, created_at DESC);
CREATE INDEX share_link_creator ON share_link (tenant_id, created_by);

CREATE TABLE share_access_log (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    share_link_id  uuid NOT NULL REFERENCES share_link (id) ON DELETE CASCADE,
    action         text NOT NULL CHECK (action IN ('view', 'unlock', 'deliver', 'upload', 'accept')),
    external_actor text NOT NULL DEFAULT '',
    ip             text NOT NULL DEFAULT '',
    detail         text NOT NULL DEFAULT '',
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX share_access_log_link ON share_access_log (share_link_id, created_at DESC);

-- External provenance on existing work tables (Scheme B: internal user columns remain NOT NULL).
-- Internal rows leave share_link_id NULL (0 extra bytes via PostgreSQL null bitmap) and
-- external_visible false so internal files are never exposed by accident.
ALTER TABLE attachment
    ADD COLUMN external_visible boolean NOT NULL DEFAULT false,
    ADD COLUMN share_link_id uuid REFERENCES share_link (id) ON DELETE SET NULL,
    ADD COLUMN external_actor text NOT NULL DEFAULT '';
CREATE INDEX attachment_share ON attachment (share_link_id) WHERE share_link_id IS NOT NULL;

ALTER TABLE deliverable_submission
    ADD COLUMN share_link_id uuid REFERENCES share_link (id) ON DELETE SET NULL,
    ADD COLUMN external_actor text NOT NULL DEFAULT '';
CREATE INDEX deliverable_submission_share ON deliverable_submission (share_link_id) WHERE share_link_id IS NOT NULL;

ALTER TABLE work_item_event
    ADD COLUMN share_link_id uuid REFERENCES share_link (id) ON DELETE SET NULL,
    ADD COLUMN external_actor text NOT NULL DEFAULT '';
CREATE INDEX work_item_event_share ON work_item_event (share_link_id) WHERE share_link_id IS NOT NULL;

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['share_link', 'share_access_log'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant()) WITH CHECK (tenant_id = app_tenant())',
                       t || '_isolation', t);
    END LOOP;
END $$;
