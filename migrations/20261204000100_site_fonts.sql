-- Fonts uploaded by admins (WOFF2). They are served as they are, under a
-- generated family name; `name` is only shown in the admin area.
CREATE TABLE site_fonts (
    id           uuid PRIMARY KEY,
    name         text NOT NULL CHECK (length(name) BETWEEN 1 AND 60),
    storage_path text NOT NULL,
    byte_size    integer NOT NULL CHECK (byte_size > 0),
    created_at   timestamptz NOT NULL DEFAULT now()
);
