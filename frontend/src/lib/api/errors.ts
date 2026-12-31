/**
 * backend のエラー envelope `{ error: { code, message, detail? } }` を表示文言に変換する。
 *
 * `message` は英語のデバッグ用の文字列なので表示しない。表示文言はParaglideメッセージ
 * (`messages/{locale}.json`)で持つ。`code` だけでは「入力内容を確認してください」までしか
 * 言えないため、値を見せないと直しようがない422には `detail` が付く。こちらは
 * `kind` で場合分けし、サーバーが渡した値(タイトル・軸名・公開範囲)を差し込んで組み立てる
 * (→ `src/api/error_detail.rs`)。
 */
import * as m from '#lib/paraglide/messages.js';
import type { components } from '#lib/api/schema.js';
import { isLoopbackHost } from '#lib/loopback.ts';

export type ErrorCode = components['schemas']['ErrorCode'];

export const MESSAGES: Record<ErrorCode, () => string> = {
	not_found: m.error_not_found,
	unauthorized: m.error_unauthorized,
	forbidden: m.error_forbidden,
	owner_account_locked: m.error_owner_account_locked,
	invalid_credentials: m.error_invalid_credentials,
	incorrect_current_password: m.error_incorrect_current_password,
	password_confirmation_required: m.error_password_confirmation_required,
	invalid_recovery_code: m.error_invalid_recovery_code,
	too_many_requests: m.error_too_many_requests,
	invalid_request_body: m.error_invalid_request_body,
	file_too_large: m.error_file_too_large,
	file_too_large_for_disk: m.error_file_too_large_for_disk,
	database_unavailable: m.error_database_unavailable,
	internal_error: m.error_internal_error,
	conflict: m.error_conflict,
	config_unreadable: m.error_config_unreadable,
	folder_unreachable: m.error_folder_unreachable,
	insufficient_storage: m.error_insufficient_storage,
	trash_unavailable: m.error_trash_unavailable,
	overwrite_not_trashed: m.error_overwrite_not_trashed,
	scan_running: m.error_scan_running,
	entry_in_use: m.error_entry_in_use,
	share_read_only: m.error_share_read_only,
	move_source_left: m.error_move_source_left,
	move_contains_links: m.error_move_contains_links
};

/** 想定外の形のレスポンスなどに使う汎用文言。 */
export const GENERIC_ERROR_MESSAGE = m.error_generic;

/** サーバーから応答がなかった (コンピューターのスリープ・WebLAV の終了・Wi-Fi の切断など)。`client.ts` が投げる。 */
export class NoResponseError extends Error {
	override name = 'NoResponseError';
}

/**
 * 応答がなかったときの文言。WebLAV を実行しているコンピューター自身で開いているときは、
 * 電源も Wi-Fi も関係ないので、WebLAV が実行中かだけを確認してもらう。
 */
export function noResponseMessage(): string {
	return isLoopbackHost(location.hostname) ? m.error_no_response_local() : m.error_no_response();
}

/** 要求が投げた例外の表示文言。応答の本文が壊れているなど、応答がなかったとは言えないものは汎用文言にする。 */
export function thrownMessage(error: unknown): string {
	return error instanceof NoResponseError ? noResponseMessage() : GENERIC_ERROR_MESSAGE();
}

/**
 * `code` の文字列から表示文言を引く。
 *
 * envelope ではなく `code` だけが手元にある経路のためにある。ブラウザーが直接開いた
 * ファイルの取得に失敗すると、サーバーは `/?error=<code>` へ送ってくる
 * (→ `src/api/browser.rs`)。
 * 知らない値は汎用文言に落とす。URL は利用者が書き換えられるため。
 */
export function messageForCode(code: string | null): string {
	return isErrorCode(code) ? MESSAGES[code]() : GENERIC_ERROR_MESSAGE();
}

function isErrorCode(value: unknown): value is ErrorCode {
	return typeof value === 'string' && Object.hasOwn(MESSAGES, value);
}

/**
 * openapi-fetch の `error` (パース済み body) から envelope の中身を取り出す。
 * 本文なしの 5xx では `undefined`、text/plain 応答では文字列になることがあるため、
 * 型に頼らず実行時に形を確認する。
 */
function unwrapError(body: unknown): { code?: unknown; detail?: unknown } | undefined {
	if (typeof body !== 'object' || body === null) return undefined;
	const error = (body as { error?: unknown }).error;
	if (typeof error !== 'object' || error === null) return undefined;
	return error as { code?: unknown; detail?: unknown };
}

/** パスワードの確かめ直しが要ると断った応答か (→ docs/access.md「操作の前のパスワードの確認」)。 */
export function isPasswordConfirmationRequired(body: unknown): boolean {
	return errorCode(body) === 'password_confirmation_required';
}

/**
 * パスワードの確かめ直しを利用者がやめた応答か (→ `#lib/api/client.ts`)。自分でやめたので、
 * 失敗として知らせない。やめたときは断られた応答がそのまま呼び出し側に届くので、見分け方は同じ。
 */
export function isConfirmationCancelled(body: unknown): boolean {
	return isPasswordConfirmationRequired(body);
}

/** envelope から `code` を取り出す。 */
export function errorCode(body: unknown): ErrorCode | undefined {
	const code = unwrapError(body)?.code;
	return isErrorCode(code) ? code : undefined;
}

type ValidationDetail = components['schemas']['ValidationDetail'];

/**
 * 422 の内訳から表示文言を組み立てる。未知の `kind` (サーバーだけ先に更新された場合)
 * では `undefined` を返し、呼び出し側が `code` の汎用文言に落とす。
 */
function detailMessage(detail: ValidationDetail): string | undefined {
	switch (detail.kind) {
		case 'privateGroupNeedsOwnPrivate':
			return m.contents_form_visibility_private_group_error();
		case 'groupChildrenNotOwnPrivate':
			return m.contents_form_visibility_group_children_error();
		case 'invalidFilePattern':
			return m.error_detail_invalid_file_pattern({ pattern: detail.pattern });
		case 'hiddenPatternNotName':
			return m.error_detail_hidden_pattern_not_name({ pattern: detail.pattern });
		case 'axisNameHasBraces':
			return m.error_detail_axis_name_braces();
		case 'axisNameTaken':
			return m.error_detail_axis_name_taken({ name: detail.name });
		case 'axisNameReserved':
			return m.error_detail_axis_name_reserved({ name: detail.name });
		case 'importAxisInvalid':
			return m.error_detail_import_axis_invalid({ name: detail.name });
		case 'templateUnknownAxis':
			return m.error_detail_template_unknown_axis({ name: detail.name });
		case 'axisInUseByTemplate':
			return m.error_detail_axis_in_use_by_template({ name: detail.name });
		case 'usernameTaken':
			return m.error_detail_username_taken({ name: detail.name });
		case 'lastAdmin':
			return m.error_detail_last_admin();
		case 'rootNameTaken':
			return m.error_detail_root_name_taken({ name: detail.name });
		case 'rootAlreadyRegistered':
			return m.error_detail_root_already_registered({ name: detail.name });
		case 'rootInsideOwnDirs':
			return m.error_detail_root_inside_own_dirs();
		case 'archiveFolderMissing':
			return m.error_detail_archive_folder_missing();
		case 'archiveFolderUnreadable':
			return unreadableFolderMessage(detail.path);
		case 'folderUnreadable':
			return unreadableFolderMessage(detail.name);
		case 'backupInvalid':
			return m.error_detail_backup_invalid();
		case 'backupTooNew':
			return m.error_detail_backup_too_new({ appVersion: detail.appVersion });
		case 'entryNameInvalid':
			return m.error_detail_entry_name_invalid();
		case 'entryNameHidden':
			return m.error_detail_entry_name_hidden();
		case 'entryContainsHidden':
			return m.error_detail_entry_contains_hidden();
		case 'entryNameTaken':
			return m.error_detail_entry_name_taken({ name: detail.name });
		case 'transferIntoItself':
			return m.error_detail_transfer_into_itself();
		case 'entryProtected':
			return m.error_detail_entry_protected();
		case 'portBlockedByBrowsers':
			return m.error_detail_port_blocked_by_browsers({ port: detail.port });
		case 'portUnavailable':
			return m.error_detail_port_unavailable({ port: detail.port });
		case 'passwordTooShort':
			return m.error_detail_password_too_short({ minLength: detail.minLength });
		default:
			return undefined;
	}
}

/** 読めなかった場所の文言。登録前の確認でも出す。空文字は登録先そのもの (→ `src/api/error_detail.rs`)。 */
export function unreadableFolderMessage(path: string): string {
	return path === ''
		? m.error_detail_archive_folder_unreadable_root()
		: m.error_detail_archive_folder_unreadable({ path });
}

/** envelope から `detail` を取り出す。 */
export function errorDetail(body: unknown): ValidationDetail | undefined {
	const detail = unwrapError(body)?.detail;
	if (typeof detail !== 'object' || detail === null) return undefined;
	if (typeof (detail as { kind?: unknown }).kind !== 'string') return undefined;
	return detail as ValidationDetail;
}

/** 表示文言を返す。`detail` があればそれを優先し、無ければ `code`、不明なら汎用文言。 */
export function errorMessage(body: unknown): string {
	const detail = errorDetail(body);
	if (detail) {
		const message = detailMessage(detail);
		if (message !== undefined) return message;
	}
	const code = errorCode(body);
	return code ? MESSAGES[code]() : GENERIC_ERROR_MESSAGE();
}
