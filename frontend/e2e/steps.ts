// 複数の筋で使う画面の操作。文言は画面の英語 (messages/en.json) そのまま。
import { expect, type Page } from '@playwright/test';

/**
 * 見せているリカバリコードをファイルに保存してから「I've kept it」を押し、コードを返す。
 * コピーはヘッドレスのブラウザーではクリップボードの許可が要るので、保存で済ませる。
 */
export async function keepRecoveryCode(page: Page): Promise<string> {
	const output = page.locator('output');
	await expect(output).toHaveText(/^\s*[0-9A-Z]{5}(-[0-9A-Z]{5}){3}\s*$/);
	const code = ((await output.textContent()) ?? '').trim();
	const kept = page.getByRole('button', { name: "I've kept it" });
	// コピー・保存・印刷のどれかをするまで押せない。
	await expect(kept).toBeDisabled();
	const download = page.waitForEvent('download');
	await page.getByRole('button', { name: 'Save to file' }).click();
	await download;
	await kept.click();
	return code;
}

/** 開いているログイン画面に入力して送る。成功・失敗のどちらを待つかは呼び出し側が決める。 */
export async function submitLogIn(page: Page, username: string, password: string): Promise<void> {
	await page.getByRole('textbox', { name: 'Username' }).fill(username);
	await page.getByRole('textbox', { name: 'Password', exact: true }).fill(password);
	await page.getByRole('button', { name: 'Log in' }).click();
}

/** パスワードの照合 (Argon2) を含む操作の結果を待つ時間。Argon2 は重く、機械が混んでいると既定の5秒を超えるため。 */
export const PASSWORD_HASH_TIMEOUT = 15_000;

/** 行の ⋮ のボタン。名前には行の名前が入る (→ docs/ui.md「UI 全般」)。 */
export function rowActions(page: Page, name: string) {
	return page.getByRole('button', { name: `Actions for ${name}`, exact: true });
}
