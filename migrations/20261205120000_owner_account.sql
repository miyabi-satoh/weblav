-- macOS のアプリウィンドウで使う、このコンピューターのアカウントを一意に識別する。
ALTER TABLE users ADD COLUMN is_owner INTEGER NOT NULL DEFAULT 0 CHECK (is_owner IN (0, 1));

CREATE UNIQUE INDEX users_single_owner ON users (is_owner) WHERE is_owner = 1;
