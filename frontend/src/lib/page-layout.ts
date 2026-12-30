/**
 * 画面の骨組みで共有する class。個々の画面に同じ文字列を書かない。
 */
import { browseGutterClass } from '#lib/list-row.ts';

/** 見出し (`<h1>`) の文字の大きさ。閲覧側・管理画面とも同じ大きさで置く (→ docs/ui.md「UI 全般」)。 */
export const pageHeadingTextClass = 'text-lg font-semibold';

/** 区画の見出し (`<h2>`)。 */
export const sectionHeadingClass = 'text-base font-semibold';

/** 編集ページ (コンテンツ・共有・ユーザー) の上部の、戻るリンクと見出しの段を包む外枠。 */
export const editPageHeaderClass = 'px-4 pt-4 md:px-6';

/** 編集ページの見出しの段。見出し (`pageHeadingInRowClass`) と横に並べるボタン。 */
export const editPageHeadingRowClass = 'mt-2 flex items-start gap-2';

/** 横にボタンを並べる段の見出し (`<h1>`)。長いタイトルは折り返し、ボタンの場所を残す。 */
export const pageHeadingInRowClass = `min-w-0 flex-1 wrap-anywhere ${pageHeadingTextClass}`;

/** 閲覧側の画面の見出し (`<h1>`)。管理画面の見出しの段は `adminPageHeaderClass` を使う。 */
export const pageHeadingClass = `mb-4 ${pageHeadingTextClass}`;

/**
 * 管理画面の見出しの段 (見出しと、横に並べるボタン)。中身との間は組と組の 24px (→ docs/ui.md「UI 全般」)。
 * 中の見出しには `pageHeadingTextClass` を使う。
 */
export const adminPageHeaderClass = 'mb-6 flex flex-wrap items-center justify-between gap-4';

/**
 * 管理画面の本文の外枠。左右の余白はタブ (`nav-tabs.ts`) と揃える。
 */
export const adminPageClass = 'p-4 md:px-6';

/**
 * 管理画面の一覧の表を包む帯。本文の余白を越えて端から端まで
 * 面の色で塗り、上下に罫を引く (→ docs/ui.md「UI 全般」)。端の列の文字は本文の余白の線に揃える。
 * `adminPageClass` の中に置く。端の列の余白を変えたら、`layout.css` の `row-link-after-handle`・`row-link-before-handle` と、
 * コンテンツ管理の一覧の掴んだ行の複製の余白も合わせる。
 */
export const adminTableBandClass =
	'-mx-4 border-y bg-background md:-mx-6 [&_td:first-child]:pl-4 [&_td:last-child]:pr-4 [&_th:first-child]:pl-4 [&_th:last-child]:pr-4 md:[&_td:first-child]:pl-6 md:[&_td:last-child]:pr-6 md:[&_th:first-child]:pl-6 md:[&_th:last-child]:pr-6';

/**
 * 管理画面の、行を縦に並べる一覧 (`listClass`) を包む。表の帯 (`adminTableBandClass`) と同じく、本文の余白を越えて
 * 端から端まで置く。行の中の左右の余白は `adminListRowGutterClass` にし、文字を本文の余白の線に揃える。
 * `adminPageClass` の中に置く。
 */
export const adminListBandClass = '-mx-4 md:-mx-6';

/** `adminListBandClass` の中の行の左右の余白。 */
export const adminListRowGutterClass = 'px-4 md:px-6';

/** 管理画面の一覧が空のときの文言。`adminPageClass` の中に置くので、左右の余白は持たない。 */
export const adminEmptyTextClass = 'text-sm text-muted-foreground';

/** 一覧が空のときの文言。 */
export const pageEmptyTextClass = `${browseGutterClass} text-sm text-muted-foreground`;

/**
 * 読み物のページ (マニュアル・ライセンス) の外枠と、その見出しまわり。
 * 一覧を並べる画面と違い、本文を読ませるので幅を絞り、見出しも大きく取る。
 */
export const docPageClass = 'mx-auto w-full max-w-2xl px-6 py-10';

/** 見出しの上に置く小さな肩書き。 */
export const docPageEyebrowClass = 'text-xs tracking-wide text-muted-foreground';

/** 読み物のページの `<h1>`。 */
export const docPageHeadingClass = 'mt-2 text-2xl font-bold';

/** 見出しの下のリード文。 */
export const docPageLeadClass = 'mt-3 text-sm text-muted-foreground';

/** 枠で囲んだリスト。行の区切りは一覧と同じ `listItemClass` (`list-row.ts`) を使う。 */
export const docListClass = 'overflow-hidden rounded-lg border';

/**
 * マニュアル (`/help`) の外枠。タブレット以上では目次を左のサイドバーに固定し、
 * 本文を読み進めてもサイドバーが流れないようにする (→ docs/help.md)。
 * スマートフォン幅では並べる幅が無いので、`docPageClass` と同じ1段の縦並びのまま。
 * `docPageClass` (→ `/licenses` と共有) は幅を絞ったままにしたいので、
 * こちらは別に定義する。
 */
export const helpPageClass = 'mx-auto w-full max-w-5xl px-6 py-10 md:flex md:items-start md:gap-10';

/** マニュアルのサイドバー。ヘッダーの下に少し余白を置いて貼り付く。 */
export const helpSidebarClass = 'md:sticky md:top-20 md:w-56 md:shrink-0';

/** マニュアルの本文側。サイドバーと並ぶ幅では、縦並び用の上余白を消す。 */
export const helpContentClass = 'mt-10 min-w-0 flex-1 md:mt-0';

/**
 * カード1枚だけの画面 (ログイン・リカバリコードでの再設定) の外枠。
 *
 * 共通ヘッダー分を差し引いた残り高さではなく、ビューポート全体 (`fixed inset-0`) を基準に
 * 上下中央にする (ヘッダーの高さの分だけ見た目の中心が下にずれるのを避けるため)。
 * 共通ヘッダー (`+layout.svelte`) は `relative z-10` + `bg-background` でこの上に重なる。
 */
export const centeredPageClass = 'fixed inset-0 overflow-y-auto bg-ground';

/**
 * 上の枠の中で中央寄せするコンテナ。スクロール用 (`overflow-y-auto`) と分けてあるのは、
 * 同じ要素に付けると、低いビューポートでカードがビューポートより大きくなったときに
 * 上端へスクロールできず入力欄に到達できなくなるため。
 */
export const centeredPageInnerClass = 'flex min-h-full items-center justify-center p-6';

/** 上の中央寄せに置くカード。 */
export const centeredPageCardClass = 'w-full max-w-sm';

/**
 * 本文の脇に添える、ほかの画面への控えめなリンク。押せる範囲は上下に広げる。
 * 上のカードの下端 (ログイン・リカバリコードでの再設定) と、共有の中の画面の「ホームに掲載中」の案内に置く。
 */
export const mutedLinkClass =
	'relative text-sm text-muted-foreground underline underline-offset-4 after:absolute after:inset-x-0 after:-inset-y-3';

/**
 * 管理画面の、区画をカードにして石垣に並べる外枠 (サイト設定と、コンテンツ・共有・ユーザーの編集、アカウント)。`masonry` を付けて使う。
 * 狭い幅では1列で 576px まで、広い幅では2列・3列 (→ docs/ui.md「UI 全般」の「サイト設定の区画」)。
 */
export const sectionGridClass = 'grid max-w-xl gap-6 lg:max-w-none lg:grid-cols-2 2xl:grid-cols-3';

/** `sectionGridClass` に並べる区画のカード。 */
export const sectionCardClass = 'flex flex-col gap-6 rounded-lg border bg-card p-4 sm:p-6';

/**
 * 選んだ値 (フォルダーの場所・パターン) と、その横の選び直すボタンを並べる段の、値の側。
 * 長い値は省略せずに折り返して全部見せる。
 */
export const pickedValueClass = 'min-w-0 flex-1 text-sm wrap-anywhere';

/**
 * 確認の文の中に出すパス。長く、区切り以外に折り返せる場所が無いので、文から分けて小さく出し、どこででも折る
 * (`break-words` では最小幅が縮まず、狭い幅でダイアログを押し広げる)。
 */
export const confirmPathClass = 'my-1 block text-xs wrap-anywhere';

/** 保存ボタンと、その横に出す状態 (保存していない変更・進み具合) を並べる段。 */
export const saveRowClass = 'flex flex-wrap items-center gap-x-3 gap-y-1';

/** サイト設定の短い欄の幅。数の欄を、いちばん長い上限 (6 桁) と単位が収まる幅に揃える (→ docs/ui.md「見た目の決めごと」)。 */
export const settingFieldWidthClass = 'w-36';

/** 一覧の上の、件数と操作を並べる段。件数だけの段と、選ぶ操作を足した段・一覧の表示の絞り込みの下・対象外のタブで同じ高さにする。 */
export const listCountRowClass = 'mt-2 flex min-h-11 items-center justify-between gap-3 text-sm';

/**
 * サイト設定の短い欄 (数・選択) の行。左にラベル、右端に欄を置く (→ docs/ui.md「UI 全般」の「サイト設定の短い欄」)。
 * 収まらなければ欄を下に折り返し、そのときも右端に揃える。
 */
export const settingRowClass =
	'flex flex-wrap items-center justify-between gap-x-4 gap-y-2 *:last:ml-auto';
