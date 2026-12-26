-- 共有を、ホームの「共有」の区画に並べるかを選べるようにする (→ docs/shares.md「ホームに並べる共有」)。
-- 今ある共有がホームから消えないよう、既定は並べる (1)。
ALTER TABLE roots ADD COLUMN on_home INTEGER NOT NULL DEFAULT 1 CHECK (on_home IN (0, 1));
