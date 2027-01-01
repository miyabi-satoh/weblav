// macOS・Windows・Linux の確認で共通の部品 (待ち・後片付け・確かめ用の WebLAV の API)。
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fsSync from 'node:fs';
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { inspect, promisify } from 'node:util';

const PASSWORD = 'e2e-password-1';
/** 確かめ用の WebLAV のポート。常用のもの (既定 8370) とぶつからない番号 */
export const PORT = 18370;

const execFileAsync = promisify(execFile);

/** ファイルやフォルダーがあるか */
export function fileExists(file) {
	return fs.access(file).then(
		() => true,
		() => false
	);
}

/** `dir` のログのファイルをつないだもの。読めなければ空 */
export function readLogs(dir) {
	return fs
		.readdir(dir)
		.then((names) => Promise.all(names.map((name) => fs.readFile(path.join(dir, name), 'utf8'))))
		.then((texts) => texts.join(''))
		.catch(() => '');
}

/** 動いている weblav のプロセス番号 (macOS・Linux。常用のものも含む) */
export async function weblavPids() {
	try {
		const { stdout } = await execFileAsync('pgrep', ['-x', 'weblav']);
		return stdout.split('\n').filter(Boolean).map(Number);
	} catch {
		return [];
	}
}

/** `pid` の weblav が終わるまで待つ (macOS・Linux) */
export function waitExit(pid, { label = '終了', timeout } = {}) {
	return waitFor(weblavPids, (pids) => !pids.includes(pid), { label, timeout });
}

/** 待ち受けているだけのサーバーで、ポートを先に取る */
function occupyPort(port) {
	return new Promise((resolve, reject) => {
		const child = spawn(process.execPath, [
			'-e',
			`require('node:net').createServer().listen(${port}, '0.0.0.0', () => console.log('ready'))`
		]);
		child.stdout.once('data', () => resolve(child));
		child.once('error', reject);
		// 取れなければ (前の回のものが残っているなど) 終わるので、待ち続けない
		child.once('exit', (code) => reject(new Error(`ポート ${port} を取れなかった (code=${code})`)));
	});
}

/** テストが終わるまで、設定に書くポート `port` をほかのプロセスに取らせておく */
export async function occupyConfiguredPort(ctx, port) {
	const blocker = await occupyPort(port);
	ctx.defer(() => blocker.kill());
}

/** 確かめ用の config.toml を書く */
export function writeTestConfig(dir, port, openWindowOnLaunch, trayLanguage) {
	const language = trayLanguage ? `language = "${trayLanguage}"\n` : '';
	return fs.writeFile(
		path.join(dir, 'config.toml'),
		`[server]\nport = ${port}\n\n[tray]\nopen_window_on_launch = ${openWindowOnLaunch}\n${language}`
	);
}

/** データの置き場 `dir` の、WebLAV が起動して書くアドレスのファイルを読む。まだ無ければ null */
export function readAddrFile(dir) {
	return fs.readFile(path.join(dir, 'weblav.addr'), 'utf8').catch(() => null);
}

/** WebLAV が起動して書くアドレスのファイルを `read` で待ち、ポートを返す */
export async function waitAddr(read) {
	const addr = await waitFor(read, (text) => text !== null && text.includes(':'), {
		label: 'WebLAV が起動してアドレスを書く',
		timeout: 30_000
	});
	return Number(addr.trim().split(':').pop());
}

/** API が応えるまで待ち、その API を返す */
export async function waitApi(port, { database } = {}) {
	const api = new Api(port, { database });
	await waitFor(
		() => api.status('GET', '/password-policy').catch(() => 0),
		(code) => code > 0,
		{ label: 'API が応える' }
	);
	return api;
}

/**
 * 止めようとする確かめ用の WebLAV の番号を確かめ、止まったかを返す関数を返す。もう終わっていれば null
 */
export async function stoppableWeblav(pid) {
	// 0 以下の番号に送ると、プロセスグループや自分のユーザーの全プロセスに届く (kill(2))。起動に失敗した
	// アプリの番号 (NSRunningApplication の -1 など) が紛れても、ほかのアプリを巻き込まないよう断る
	if (!Number.isInteger(pid) || pid <= 0)
		throw new Error(`止めるプロセスの番号が正しくない: ${pid}`);
	// 落ちた後に番号がほかのプロセスへ使い回されていれば、送らない
	if (!(await weblavPids()).includes(pid)) return null;
	return () => weblavPids().then((pids) => !pids.includes(pid));
}

/** `pid` に SIGTERM を送って `gone` まで待ち、止まらなければ SIGKILL で止める */
export async function killAndWait(pid, gone) {
	try {
		process.kill(pid, 'SIGTERM');
	} catch {
		return;
	}
	try {
		await waitFor(gone, Boolean, { label: 'WebLAV が終わる' });
		return;
	} catch {
		// 止まらなければ (メニューや窓が開いたままなど)、強制終了する。鍵とポートを持ったままだと、次の起動が通らない
	}
	if (await gone()) return;
	try {
		process.kill(pid, 'SIGKILL');
	} catch {
		return; // 待ちの切れた直後に終わった
	}
	await waitFor(gone, Boolean, { label: 'WebLAV が強制終了で終わる' });
}

/** `dir` の確認のファイル。`names` があればそれだけ (`.test.mjs` は省ける) */
export function testFiles(dir, names) {
	return (
		names.length > 0
			? names.map((name) => (name.endsWith('.mjs') ? name : `${name}.test.mjs`))
			: fsSync.readdirSync(dir).filter((name) => name.endsWith('.test.mjs'))
	)
		.sort()
		.map((name) => path.join(dir, name));
}

/** `testFiles` のうち、無いファイルの名前。VM を起こす前に、打ち間違えた名前を見つけるため */
export const missingTests = (dir, names) =>
	testFiles(dir, names)
		.filter((file) => !fsSync.existsSync(file))
		.map((file) => path.basename(file));

/** mDNS の名前の衝突が見つかるまで待つ長さ。名乗ってから数秒〜数十秒で見つかる */
export const MDNS_SETTLE_MS = 30_000;

/** 画面を一時的に読めなかったエラー。「無い」とは違うので、`waitFor` は読めるまで待ち続ける */
export class Unreadable extends Error {}

/**
 * `read` の値が `ok` を満たすまで待ち、その値を返す。満たされなければ、最後の値か、最後に読めなかった理由を添えて落とす。
 *
 * 1回読むのに何秒もかかることがある (ホストが混んでいるときの VM など) ので、期限の前に読み始めた値では落とさず、
 * 期限を過ぎてから読み始めた値で決める。読み始めたときの古い値が期限の後に届いて、変わっていたのに落ちるのを防ぐ
 */
export async function waitFor(read, ok, { label, timeout = 10_000, interval = 200 } = {}) {
	const started = Date.now();
	let reads = 0;
	let slowest = 0;
	for (;;) {
		const readAt = Date.now();
		let last;
		let unreadable;
		try {
			const value = await read();
			if (ok(value)) return value;
			last = `最後の値: ${JSON.stringify(value)}`;
		} catch (error) {
			if (!(error instanceof Unreadable)) throw error;
			unreadable = error;
			last = `最後のエラー: ${error.message}`;
		}
		reads += 1;
		slowest = Math.max(slowest, Date.now() - readAt);
		if (readAt - started >= timeout) {
			const message = `${label ?? '待ち'}: ${timeout}ms たっても満たされない (${last}。${Date.now() - started}ms で${reads}回読み、最も長い1回は ${slowest}ms)`;
			// 読めないままなら、外側の waitFor も待ち続けられる形で投げる
			throw unreadable ? new Unreadable(message, { cause: unreadable }) : new Error(message);
		}
		await sleep(interval);
	}
}

/** 一時的に読めない (`Unreadable`) 間だけ読み直し、読めた値をそのまま返す */
export const untilReadable = (read) =>
	waitFor(read, () => true, { label: '画面を読める', timeout: 5000 });

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * 後片付けの手順を順に流す。1つが落ちても残りを片付け、落ちたものはまとめて投げる
 * (黙って流すと、マシンの状態が変わったまま確認が通るため)。
 * 落ちた手順のエラーは文言にも書く。node:test は入れ子の `errors` を `[Array]` としか出さず、どの手順が落ちたかが
 * 記録に残らないため
 */
export async function cleanUp(steps) {
	const failures = [];
	for (const step of steps) {
		try {
			await step();
		} catch (error) {
			// 手順の中で `cleanUp` を流したときは、その中で落ちた手順のエラーに開く
			failures.push(...(error instanceof AggregateError ? error.errors : [error]));
		}
	}
	if (failures.length === 0) return;
	// `inspect` は、スタックに出ない原因 (`cause`) と、起動したコマンドの出力も書く
	const details = failures.map((error) => inspect(error));
	throw new AggregateError(failures, ['後片付けの一部が落ちました', ...details].join('\n'));
}

/** ファイルやフォルダーが無いことを確かめる */
export async function assertMissing(file, message) {
	const exists = await fileExists(file);
	if (exists) throw new Error(message);
}

/** 共有の中の一覧 (`Api.browse`) の名前を、並べて返す */
export const entryNames = (browse) => browse.entries.map((entry) => entry.name).sort();

/** `text` の中に `needle` が出る回数 */
export const count = (text, needle) => text.split(needle).length - 1;

/** 共有 (`folder`) の中に作った `name` を、共有の画面と同じくごみ箱を使う形で消し、共有から無くなることを見る */
export async function deleteInShare(api, shareId, folder, name) {
	await fs.writeFile(path.join(folder, name), 'trash me');
	const { jobId } = await api.json('POST', `/shares/${shareId}/delete`, {
		json: { paths: [name], permanent: false }
	});
	const job = await api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	await assertMissing(path.join(folder, name), '消したファイルが残っている');
}

/** 共有の中の `name` を消す前の確認で、ごみ箱を使えないと返ることを見る */
export async function assertNoTrash(api, shareId, name) {
	const check = await api.json('POST', `/shares/${shareId}/delete/check`, {
		json: { paths: [name] }
	});
	assert.equal(check.trash, false, '消すと元に戻せない');
}

/** 共有 (`folder`) の中の `overwrite/<name>` に、別に作った `name` を上書きでコピーし、中身が替わることを見る */
export async function overwriteInShare(api, shareId, folder, name) {
	await fs.writeFile(path.join(folder, name), 'new');
	await fs.mkdir(path.join(folder, 'overwrite'), { recursive: true });
	await fs.writeFile(path.join(folder, 'overwrite', name), 'old');
	const { jobId } = await api.json('POST', '/shares/transfer', {
		json: {
			op: 'copy',
			from: { shareId, paths: [name] },
			to: { shareId, path: 'overwrite' },
			onConflict: 'overwrite'
		}
	});
	const job = await api.waitJob(jobId);
	assert.equal(job.state, 'succeeded', JSON.stringify(job));
	assert.equal(await fs.readFile(path.join(folder, 'overwrite', name), 'utf8'), 'new');
}

/** バックアップを取る */
export async function takeBackup(api) {
	const { ticket } = await api.json('POST', '/admin/backup/ticket');
	const download = await api.request('GET', `/admin/backup?ticket=${encodeURIComponent(ticket)}`);
	assert.equal(download.status, 200, 'バックアップを取れる');
	return download.blob();
}

/**
 * 動いている間に、管理者を作ってポートを変え、新しいポートでも前のポートでも応答することを見る。
 * 変える前に取ったバックアップを返す
 */
export async function changePortWhileRunning(api, port) {
	await api.createAdmin();
	const backup = await takeBackup(api);
	await api.changePort(port);
	await waitApi(port);
	assert.equal(await api.status('GET', '/password-policy'), 200, '前のポートでも開ける');
	return backup;
}

/** バックアップから戻す。戻すとログインは切れる */
export async function restoreBackup(api, backup) {
	const form = new FormData();
	form.append('file', backup, 'backup.zip');
	const { id } = await api.json('POST', '/admin/backup/restore/stage', { form });
	const restored = await api.json('POST', '/admin/backup/restore', { json: { id } });
	assert.deepEqual(restored, { unusablePort: null, settingsFailed: false });
}

/**
 * データを残したまま起動し直し、ログインした状態にする。
 * データを残す起動 (`fresh: false`) は macOS と Windows の `launch` だけが受け付ける。設定は、macOS では前の起動の
 * まま残り、Windows では既定で書き直す
 */
export async function relaunch(ctx) {
	const running = await ctx.launch({ fresh: false });
	await running.api.login();
	return running;
}

/**
 * 既定のブラウザーが開く先のサーバーを立てる。返すのは、ポートと、受けた要求のパス (後から増える)。
 * 開いたタブは自分で閉じる (外から開いたタブは、履歴が1つなのでスクリプトで閉じられる)
 */
export async function serveOutsidePage(ctx) {
	const requests = [];
	const server = http.createServer((req, res) => {
		requests.push(req.url);
		res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
		res.end('<!doctype html><title>weblav e2e</title><script>window.close()</script>');
	});
	await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
	ctx.defer(async () => {
		server.closeAllConnections();
		await new Promise((resolve) => server.close(resolve));
	});
	return { port: server.address().port, requests };
}

/** クッキーを持ち回る、確かめ用の WebLAV の API */
class Api {
	/** `database` は、確かめ用の管理者を作るときに書く DB のファイル */
	constructor(port, { database } = {}) {
		this.port = port;
		this.database = database;
		this.origin = `http://localhost:${port}`;
		this.cookie = '';
		/** 確かめ用の管理者の名前 */
		this.username = 'admin';
	}

	async request(method, url, { json, form } = {}) {
		const headers = { origin: this.origin };
		if (this.cookie) headers.cookie = this.cookie;
		let body;
		if (json !== undefined) {
			headers['content-type'] = 'application/json';
			body = JSON.stringify(json);
		} else if (form) body = form;
		const response = await fetch(`${this.origin}/api/v1${url}`, { method, headers, body });
		const set = response.headers.getSetCookie?.() ?? [];
		if (set.length > 0) this.cookie = set.map((c) => c.split(';')[0]).join('; ');
		return response;
	}

	async status(method, url, options) {
		return (await this.request(method, url, options)).status;
	}

	async json(method, url, options) {
		const response = await this.request(method, url, options);
		const text = await response.text();
		if (!response.ok) throw new Error(`${method} ${url}: ${response.status} ${text}`);
		return text ? JSON.parse(text) : null;
	}

	/** 確かめ用の管理者を DB に直に入れて、ログインする (→ adminInsertSql) */
	async createAdmin() {
		await runSql(this.database, adminInsertSql(this.username));
		await this.login();
	}

	login() {
		return this.json('POST', '/auth/login', {
			json: { username: this.username, password: PASSWORD }
		});
	}

	/**
	 * フォルダー選択の窓を出させる。窓が閉じると、選ばれたパス (取り消しは null) で解決する。
	 * 1回の要求は窓が閉じるのを 20 秒までしか待たないので、開いたままなら画面と同じく待ち直す (docs/folders.md「選び方」)
	 */
	async pick() {
		let body = await this.json('POST', '/admin/roots/pick');
		// 窓を操作できずに開いたままのとき、確認が止まり続けないよう打ち切る
		const deadline = Date.now() + 120_000;
		while (body.open) {
			if (Date.now() > deadline) throw new Error('フォルダー選択の窓が2分たっても閉じない');
			body = await this.json('GET', `/admin/roots/pick/${body.id}`);
		}
		return body.path;
	}

	addRoot(folderPath) {
		return this.json('POST', '/admin/roots', { json: { path: folderPath } });
	}

	browse(shareId, relative = '') {
		return this.json('GET', `/shares/${shareId}/browse?path=${encodeURIComponent(relative)}`);
	}

	/** 共有の中の一覧を読めるまで待ち、その一覧を返す (つながっていない間は、エラーが返る) */
	waitBrowse(shareId, options) {
		return waitFor(() => this.browse(shareId).catch(() => null), Boolean, options);
	}

	/** サイト設定でポートを変える */
	async changePort(port) {
		const { saved } = await this.json('GET', '/admin/server-settings');
		return this.json('PUT', '/admin/server-settings', { json: { ...saved, port } });
	}

	/** 処理 (削除・移動など) が終わるまで待ち、終わったときの進み具合を返す */
	waitJob(jobId) {
		return waitFor(
			() => this.json('GET', `/shares/jobs/${jobId}`),
			(job) => job.state !== 'running',
			{ label: '処理が終わる', timeout: 30_000 }
		);
	}
}

/**
 * `promise` が `ms` までに終わらなければ、`label` を添えて投げる。`onTimeout` は切れたときに呼ぶ
 * (止まった処理が後の呼び出しを塞ぐときに、それを止めるため)
 */
export function withTimeout(promise, ms, label, onTimeout) {
	let timer;
	return Promise.race([
		promise,
		new Promise((_, reject) => {
			timer = setTimeout(() => {
				onTimeout?.();
				reject(new Error(`${label}: ${ms}ms たっても終わらない`));
			}, ms);
		})
	]).finally(() => clearTimeout(timer));
}

/**
 * 落ちたテストの材料を `dir` に書く部品 (シナリオの枠の `captureEvidence` が使う)。1つ書けなくても残りは書くよう、
 * `attempt` は失敗を投げずに `errors` に溜める。`wrap` は手順ごとに包む処理 (待つ長さを区切るなど)
 */
export function evidenceWriter(dir, { wrap = (action) => action() } = {}) {
	const errors = [];
	const attempt = async (name, action) => {
		try {
			return await wrap(action, name);
		} catch (error) {
			errors.push(`${name}: ${error.stack || error}`);
			return null;
		}
	};
	const json = (name, value) =>
		fs.writeFile(path.join(dir, name), `${JSON.stringify(value, null, 2)}\n`);
	return {
		errors,
		attempt,
		json,
		/** 画面とウィンドウの様子を `read` で読んで残し、返す。読めなければ、その理由を残して null を返す */
		async writeWindows(read) {
			const state = await attempt('windows', read);
			await attempt('windows.json', () => json('windows.json', state ?? { error: errors.at(-1) }));
			return state;
		},
		/** `from` を `dir` の `name` に写す。無ければ写さない (起動する前に落ちたときは、ログがまだ無い) */
		copyIfExists: (from, name) =>
			fs.cp(from, path.join(dir, name), { recursive: true }).catch((error) => {
				if (error.code !== 'ENOENT') throw error;
			}),
		/** どの OS でも残す、開始時の状態・テストのメモ・落ちた理由 */
		async writeCommon(ctx) {
			await attempt('start-state.json', () => json('start-state.json', ctx.startState ?? null));
			await attempt('notes.txt', () =>
				fs.writeFile(path.join(dir, 'notes.txt'), ctx.notes.join('\n'))
			);
			await attempt('error.txt', () =>
				fs.writeFile(path.join(dir, 'error.txt'), String(ctx.error?.stack || ctx.error))
			);
		},
		/** 書けなかったものを知らせる */
		report() {
			if (errors.length) console.error('失敗時の記録の一部を残せません:', errors.join('\n'));
		}
	};
}

/** 動いている WebLAV の DB に SQL を流す。アプリが書いている間は、ロックが外れるのを待つ */
export async function runSql(file, statement) {
	const { DatabaseSync } = await import('node:sqlite');
	const db = new DatabaseSync(file, { timeout: 5000 });
	try {
		db.exec(statement);
	} finally {
		db.close();
	}
}

/**
 * 確認用の管理者を DB に直に入れる SQL 文。WebLAV を実行しているユーザーはアプリのウィンドウからしかログインできず、
 * ほかの管理者はその画面から作るため。ハッシュはサーバーの `Argon2::default()` と同じ形にする。
 */
function adminInsertSql(username) {
	const salt = crypto.randomBytes(16);
	const params = {
		message: PASSWORD,
		nonce: salt,
		parallelism: 1,
		tagLength: 32,
		memory: 19456,
		passes: 2
	};
	const hash = crypto.argon2Sync('argon2id', params);
	const b64 = (bytes) => bytes.toString('base64').replace(/=+$/, '');
	const phc = `$argon2id$v=19$m=19456,t=2,p=1$${b64(salt)}$${b64(hash)}`;
	return `INSERT INTO users (username, password_hash, role) VALUES ('${username.replaceAll("'", "''")}', '${phc}', 'admin')`;
}

/**
 * 共有の中の `folder` を HTML ページとして、`title` で登録する。開くと、スクリプトが見出しを「e2e スクリプトが動いた」に
 * 書き換え、リンク「e2e 次へ」で、見出しが「e2e 次のページ」のページへ移る
 */
export async function addHtmlPages(api, folder, title) {
	const page = (heading, rest) =>
		`<!doctype html><meta charset="utf-8"><title>weblav e2e</title><h1>${heading}</h1>${rest}`;
	await fs.writeFile(
		path.join(folder, 'index.html'),
		page(
			'e2e 読み込み前',
			'<a href="next.html">e2e 次へ</a><script type="module" src="app.js"></script>'
		)
	);
	await fs.writeFile(
		path.join(folder, 'app.js'),
		"document.querySelector('h1').textContent = 'e2e スクリプトが動いた';"
	);
	await fs.writeFile(path.join(folder, 'next.html'), page('e2e 次のページ', ''));
	const content = await api.json('POST', '/contents', {
		json: { type: 'folder', title, path: folder, visibility: 'authenticated' }
	});
	await api.json('PUT', `/contents/${content.id}`, { json: { ...content, htmlPages: true } });
}
