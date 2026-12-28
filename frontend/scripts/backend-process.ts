// 使い捨ての backend (`target/debug/weblav-service`) を起動・停止する。
// `weblav` はトレイを出すので、トレイを出さないサーバーだけの exe を使う。
// `just spec` (generate-spec.ts)・`just e2e-local` (e2e/fixtures.ts)・`just manual-shots` (manual-shots.ts)・
// `just flip-videos` (flip-videos.ts) で共有する。
//
// 一時 WEBLAV_HOME と空きポートで起動するので、開発用 DB にも、並行して動いている
// 開発サーバー (既定のポート) にも影響しない。呼び出し側は必ず `stop()` を呼ぶこと。

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import net from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { TEST_ADMIN } from './test-account.ts';

const REPO_ROOT = path.resolve(import.meta.dirname, '../..');
export const BIN_PATH = path.join(
	REPO_ROOT,
	'target',
	'debug',
	process.platform === 'win32' ? 'weblav-service.exe' : 'weblav-service'
);

export interface Backend {
	baseURL: string;
	/** マイグレーション済みの DB ファイル。起動を待ってから返すので、すぐ書き込める。 */
	dbPath: string;
	/** 起動からの標準出力・標準エラー。失敗の原因を出すときに使う。 */
	log: () => string;
	/** プロセスの終了を待ってから一時ディレクトリを消す。何度呼んでもよい。 */
	stop: () => Promise<void>;
}

/**
 * 起動した backend の DB を開いて `fn` に渡し、終わったら閉じる。
 *
 * sqlite3 の CLI ではなく node:sqlite を使うのは、Windows の実機に CLI を入れなくて済むようにするため。
 * backend が起動直後に期限切れセッションを消していることがあるので、ロックは待つ。
 */
export function withDatabase<T>(dbPath: string, fn: (db: DatabaseSync) => T): T {
	const db = new DatabaseSync(dbPath, { timeout: 5000 });
	try {
		return fn(db);
	} finally {
		db.close();
	}
}

// OSに空きポートを選ばせる。固定ポートだと、開発サーバーなどが既に使っていて起動できないことが多い。
// 選んだ後に取られることはあるので、起動できたかは waitForReady で見る。
async function getFreePort(): Promise<number> {
	return new Promise((resolve, reject) => {
		const server = net.createServer();
		server.on('error', reject);
		server.listen(0, '127.0.0.1', () => {
			const address = server.address();
			if (address && typeof address === 'object') {
				const port = address.port;
				server.close(() => resolve(port));
			} else {
				server.close();
				reject(new Error('空きポートの確保に失敗しました'));
			}
		});
	});
}

/**
 * 起動した backend が応答できるようになるまで待ち、待ち受けたアドレスを返す。
 * ADR: 応答の有無ではなく、その backend が自分の WEBLAV_HOME に書くアドレスのファイル (`weblav.addr`。応答できるように
 * なってから書く) で見る。空きポートを選んでから起動するまでの間に、並べて流すほかのテストの backend が同じポートを取ると、
 * こちらは bind に失敗して終わるのに、health にはほかの backend が答え、2つのテストが同じサーバーを使うことになるため。
 */
async function waitForReady(home: string, timeoutMs: number, proc: ChildProcess): Promise<string> {
	const deadline = Date.now() + timeoutMs;
	const addrPath = path.join(home, 'weblav.addr');
	let ended: string | null = null;
	let spawnError: Error | null = null;
	proc.once('exit', (code, signal) => {
		ended = `code=${code} signal=${signal}`;
	});
	// 実行ファイルが無いなど、起動そのものの失敗はやり直しても同じなので、やり直さずに投げる。
	proc.once('error', (err) => {
		spawnError = err;
	});
	while (Date.now() < deadline) {
		if (existsSync(addrPath)) {
			const addr = readFileSync(addrPath, 'utf8').trim();
			if (addr !== '') return addr;
		}
		if (spawnError !== null) throw spawnError;
		if (ended !== null) throw new BackendExited(ended);
		await new Promise((r) => setTimeout(r, 100));
	}
	throw new Error(`backendが${timeoutMs}ms以内に起動しませんでした: ${home}`);
}

/**
 * 起動を待つ上限。テスト1本ごとに新しい DB を作ってマイグレーションするので、並べて流す遅い CI でも足りる長さにする。
 */
const STARTUP_TIMEOUT_MS = 30_000;

/** 起動の途中で backend が終わった (ポートを取られたなど)。別のポートでやり直す。 */
class BackendExited extends Error {
	log = '';
	constructor(detail: string) {
		super(`backendプロセスが起動前に終了しました(${detail})`);
	}
}

// SIGTERM送信後、プロセスが実際に終了するまで待つ(掴んでいるDBファイルを残したまま
// 一時ディレクトリを削除しないため)。無反応な場合に備えてタイムアウトでSIGKILLする。
async function killAndWait(proc: ChildProcess, timeoutMs = 5000): Promise<void> {
	// 起動に失敗したプロセス (pid が無い) は exit を出さないので待たない。
	if (proc.pid === undefined || proc.exitCode !== null || proc.signalCode !== null) return;
	await new Promise<void>((resolve) => {
		// SIGKILL も届かない (kill に失敗した) ときに片付けが止まったままにならないよう、その後も少し待って打ち切る。
		const timer = setTimeout(() => {
			proc.kill('SIGKILL');
			giveUp = setTimeout(resolve, 2000);
		}, timeoutMs);
		let giveUp: ReturnType<typeof setTimeout> | undefined;
		proc.once('exit', () => {
			clearTimeout(timer);
			clearTimeout(giveUp);
			resolve();
		});
		proc.kill('SIGTERM');
	});
}

/** 管理者 (test-account.ts の TEST_ADMIN) を1人入れる。 */
export function insertTestAdmin(dbPath: string): void {
	withDatabase(dbPath, (db) =>
		db
			.prepare(
				"INSERT INTO users (username, password_hash, role, recovery_code_hash) VALUES (?, ?, 'admin', ?)"
			)
			.run(TEST_ADMIN.username, TEST_ADMIN.passwordHash, TEST_ADMIN.recoveryCodeHash)
	);
}

/**
 * 起動したまま、まだ止めていない backend の片付け。
 * 1つのスクリプトが続けて複数を起動する (→ manual-shots.ts・e2e/fixtures.ts) と、後のものの起動待ちで中断されたとき、
 * 先に起動したものは呼び出し側の finally に届かない (下の `onInterrupt` が終了させるため)。まとめて片付ける。
 */
const liveBackends = new Set<() => Promise<void>>();

/**
 * 呼び出し側の片付けが流れずにプロセスが終わるとき (Playwright のワーカーが時間切れや2度目の Ctrl-C で止められたなど) に、
 * 起動したままの backend を止め、一時ディレクトリを消す。exit では待てないので、同期でできることだけをする。
 */
const syncCleanups = new Set<() => void>();
process.once('exit', () => {
	for (const cleanup of syncCleanups) cleanup();
});

/**
 * backend を起動し、応答できるようになるまで待つ (→ waitForReady)。起動に失敗したら、ログを出して片付けてから投げる。
 * `tmpPrefix` は一時 WEBLAV_HOME の名前の頭 (どのスクリプトの残骸か分かるようにする)。
 */
export async function startBackend(tmpPrefix: string): Promise<Backend> {
	// 空きポートを選んでから起動するまでの間に取られることがある (→ waitForReady)。そのときは別のポートで起動し直す。
	for (let attempt = 1; ; attempt++) {
		try {
			return await startBackendOnce(tmpPrefix);
		} catch (err) {
			if (!(err instanceof BackendExited)) throw err;
			// 設定の誤りなどで起動できないときも、ここで同じ回数だけやり直してから、最後のログを出して投げる。
			if (attempt >= 3) {
				console.error('--- backend log ---\n' + err.log);
				throw err;
			}
		}
	}
}

async function startBackendOnce(tmpPrefix: string): Promise<Backend> {
	const port = await getFreePort();
	const home = mkdtempSync(path.join(tmpdir(), tmpPrefix));
	let dataHome = '';
	let proc: ChildProcess;
	try {
		writeFileSync(
			path.join(home, 'config.toml'),
			`[server]\nbind = "127.0.0.1"\nport = ${port}\n\n[log]\nfilter = "info"\noutput = "stdout"\n\n[session]\nsecret = ""\nsecure_cookie = false\nexpiry_days = 14\n`
		);
		// 共有の中で消したものを、使う人のごみ箱 (~/.local/share/Trash) へ送らないよう、Linux などのごみ箱の置き場を
		// 使い捨てにする。テストのフィクスチャ (target/ の下) と同じディスクに置く。別のディスクだと、ごみ箱へ送るときに
		// 写し直しになるため。macOS のごみ箱 (Finder と同じもの) は変えられない。
		dataHome = mkdtempSync(path.join(REPO_ROOT, 'target', `${tmpPrefix}xdg-`));
		proc = spawn(BIN_PATH, [], {
			env: { ...process.env, WEBLAV_HOME: home, XDG_DATA_HOME: dataHome },
			stdio: ['ignore', 'pipe', 'pipe']
		});
	} catch (err) {
		rmSync(home, { recursive: true, force: true });
		if (dataHome !== '') rmSync(dataHome, { recursive: true, force: true });
		throw err;
	}
	// 起動の後に出る error (止めるときの kill の失敗など) で、呼び出し側のプロセスごと落ちないようにする。
	// 起動の失敗は waitForReady が見る。
	proc.on('error', () => {});
	let log = '';
	proc.stdout?.on('data', (d) => (log += d));
	proc.stderr?.on('data', (d) => (log += d));

	const removeDirs = () => {
		// Windows では終了の直後もウイルス対策ソフト等が DB を掴んでいることがあるので、やり直す。
		// 片方を消せなくても、もう片方は消す。
		try {
			rmSync(home, { recursive: true, force: true, maxRetries: 5 });
		} finally {
			rmSync(dataHome, { recursive: true, force: true, maxRetries: 5 });
		}
	};
	const syncCleanup = () => {
		proc.kill('SIGKILL');
		try {
			removeDirs();
		} catch {
			// 終わる間際なので、消せなくても続ける。
		}
	};
	syncCleanups.add(syncCleanup);

	const stop = async () => {
		liveBackends.delete(stop);
		syncCleanups.delete(syncCleanup);
		await killAndWait(proc);
		try {
			removeDirs();
		} catch (err) {
			// 片付けの失敗で、呼び出し側の結果 (テストの成否など) を覆さない。
			console.warn(`一時ディレクトリを消せませんでした (${home}):`, err);
		}
	};

	liveBackends.add(stop);

	// 起動待ちの間は、呼び出し側がまだ片付けを持っていない。Ctrl-C で抜けても残さない。
	// 先に起動した backend も、終了させる前にまとめて片付ける (→ `liveBackends`)。
	const onInterrupt = () => {
		void Promise.all([...liveBackends].map((stopBackend) => stopBackend())).finally(() =>
			process.exit(130)
		);
	};
	process.once('SIGINT', onInterrupt);

	let addr: string;
	try {
		// db::migrate() は応答できるようになる前に済むので、アドレスのファイルがあれば DB は書き込める。
		addr = await waitForReady(home, STARTUP_TIMEOUT_MS, proc);
	} catch (err) {
		if (err instanceof BackendExited) err.log = log;
		else console.error('--- backend log ---\n' + log);
		await stop();
		throw err;
	} finally {
		process.off('SIGINT', onInterrupt);
	}
	return { baseURL: `http://${addr}`, dbPath: path.join(home, 'weblav.db'), log: () => log, stop };
}
