-- Sharing private albums with users (#28).

-- Who a private album is shared with, and as what. A share covers the
-- album's child albums too, unless a child is shared with the same user
-- itself: the nearest share on the album path applies (decided in
-- crates/core, permissions::effective_share). Shares count only while the
-- album is effectively private; they stay when it becomes public or
-- unlisted, and count again when it becomes private.
CREATE TABLE album_shares (
    album_id    uuid NOT NULL REFERENCES albums (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role        text NOT NULL CHECK (role IN ('viewer', 'editor')),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (album_id, user_id)
);

CREATE INDEX album_shares_user_idx ON album_shares (user_id);
