-- 共有の中のフォルダーを、中の HTML をそのまま開くページとして見せられるようにする (→ `src/api/html_pages.rs`)。
-- 別の種類にせず `list_view` と同じく folder の見せ方にするのは、場所・絞り込み・共有の移動への追従を同じ仕組みで扱い、
-- 登録した後からも切り替えられるようにするため。見せ方は1つだけ選ぶので、`list_view` と同時には真にならない。
ALTER TABLE contents ADD COLUMN html_pages INTEGER NOT NULL DEFAULT 0
    CHECK (html_pages IN (0, 1) AND NOT (html_pages = 1 AND list_view = 1));
