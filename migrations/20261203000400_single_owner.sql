-- There is exactly one owner. The unique index in the baseline allows at most
-- one; this adds "at least one, and active", checked at the end of each
-- transaction so the role can be handed over (old owner becomes admin, an
-- admin becomes owner) within one transaction.

ALTER TABLE users ADD CONSTRAINT users_owner_active CHECK (role <> 'owner' OR NOT deactivated);

CREATE FUNCTION users_keep_owner() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM users WHERE role = 'owner') THEN
        RAISE EXCEPTION 'the owner role can be handed over, not removed'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER users_keep_owner
    AFTER UPDATE OF role OR DELETE ON users
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    WHEN (OLD.role = 'owner')
    EXECUTE FUNCTION users_keep_owner();
