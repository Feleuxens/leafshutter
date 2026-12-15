-- --- API token scope for originals --------------------------------------------

-- `media:originals` lets a token download originals unchanged, with all their
-- metadata, from its user's own albums (all albums for admins). See
-- docs/privacy-security.md, "API tokens".
ALTER TABLE api_tokens DROP CONSTRAINT api_tokens_scopes_check;
ALTER TABLE api_tokens ADD CONSTRAINT api_tokens_scopes_check
    CHECK (cardinality(scopes) >= 1
           AND scopes <@ ARRAY['albums:read', 'albums:write', 'media:upload', 'media:originals']);
