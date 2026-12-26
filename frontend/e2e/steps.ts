// 複数の筋で使う画面の操作。文言は画面の英語 (messages/en.json) そのまま。
import { expect, type Locator, type Page } from '@playwright/test';

/** `scope` の中に見せているリカバリコードが出るのを待って読む。 */
export async function readRecoveryCode(scope: Page | Locator): Promise<string> {
	const output = scope.locator('output');
	await expect(output).toHaveText(/^\s*[0-9A-Z]{5}(-[0-9A-Z]{5}){3}\s*$/);
	return ((await output.textContent()) ?? '').trim();
}

/**
 * 見せているリカバリコードをファイルに保存してから「I've kept it」を押し、コードを返す。
 * コピーはヘッドレスのブラウザーではクリップボードの許可が要るので、保存で済ませる。
 */
export async function keepRecoveryCode(page: Page): Promise<string> {
	const code = await readRecoveryCode(page);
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

// 撮影のスクリプトと同じ値を使う (→ ./helpers.ts)。
export { PASSWORD_HASH_TIMEOUT } from './helpers.ts';

/** 行の ⋮ のボタン。名前には行の名前が入る (→ docs/ui.md「UI 全般」)。 */
export function rowActions(page: Page, name: string) {
	return page.getByRole('button', { name: `Actions for ${name}`, exact: true });
}
