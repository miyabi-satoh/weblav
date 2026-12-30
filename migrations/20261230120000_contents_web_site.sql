-- 共有の中のフォルダーを、中の HTML ごと Web サイトとして開けるようにする (→ `src/api/sites.rs`)。
-- 別の種類にせず `list_view` と同じく folder の見方にするのは、場所・絞り込み・共有の移動への追従を同じ仕組みで扱い、
-- 作った後からも切り替えられるようにするため。`list_view` と同時にはオンにしない (`api::contents::update_content`)。
ALTER TABLE contents ADD COLUMN web_site INTEGER NOT NULL DEFAULT 0 CHECK (web_site IN (0, 1));
