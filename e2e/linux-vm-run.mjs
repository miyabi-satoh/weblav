// `just linux-check-vm <VM> [テスト...]` の入口。Linux の確認 (linux-run.mjs) を VM の中で回す。
//
// 手元の画面・キーボード・フォーカスを使わず、Hyprland (arch-hyprland) と GNOME (ubuntu-2404・ubuntu-2604) を回せる。
// VM は vm-checks の Linux の流し手 (vm.sh run) が、VM の鍵を取り、WebLAV 用のイメージ (weblav-<VM>。e2e/vm-setup/ で
// 共通のイメージに足したもの) をディスクに書かずに起こし、デスクトップのセッションが立ってから、このスクリプトを
// --in-vm で呼ぶ。終わったら (落ちても中断しても) 流し手が VM を止めて鍵を外す。
// VM の中では、配る .deb を入れてから回す。Ubuntu は apt で、Arch は AUR と同じ PKGBUILD (packaging/aur/PKGBUILD.in) で
// パッケージを作って pacman で入れる。どちらも依存を引いて入れるので、配る形の依存だけで動くかも見る。
// .deb は、今のコミットと同じ中身で release-linux の workflow が作ったもの (`--deb <ファイル>` で別のものを指せる)
import { execFile, execFileSync, spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { StringDecoder } from 'node:string_decoder';
import { gitFilesNeedingRebuild } from './lib/build-freshness.mjs';
import { missingTests } from './lib/common.mjs';
import { MEDIA, makeMedia } from './lib/media.mjs';
import { LOCAL_ONLY_DIRS, runOutDir, vmChecksRunner } from './lib/vm-runner.mjs';

const execFileAsync = promisify(execFile);
const e2eDir = import.meta.dirname;
const repoRoot = path.resolve(e2eDir, '..');
const VMS = ['arch-hyprland', 'ubuntu-2404', 'ubuntu-2604'];
const WORKFLOW = 'release-linux.yml';
/** 1回の長さの見込み (分)。過ぎた回は固まったものとみなされ、次に VM の鍵を取る流し手が止める */
const MINUTES = 45;
const failureDir = path.join(e2eDir, 'failures', 'linux');

const log = (message) => console.log(`[linux-check-vm] ${message}`);
const fail = (message) => {
	console.error(`[linux-check-vm] ${message}`);
	process.exit(1);
};

/** VM の中のシェルに渡す引数を引用する */
const quote = (arg) => `'${arg.replaceAll("'", "'\\''")}'`;

// ---- 手元: .deb を選び、流し手に VM を起こさせる ----

async function onHost(args) {
	let debArg = null;
	const positional = [];
	for (let i = 0; i < args.length; i++) {
		if (args[i] === '--deb') {
			debArg = args[++i];
			if (!debArg) fail('--deb には .deb のファイルを続けてください');
		} else if (args[i].startsWith('-'))
			fail(`知らない引数です: ${args[i]} (使えるのは --deb <ファイル>)`);
		else positional.push(args[i]);
	}
	const [vm, ...tests] = positional;
	if (!VMS.includes(vm)) fail(`VM を選んでください: ${VMS.join('・')}`);
	// 名前を打ち間違えたまま VM を起こして .deb を入れてから落ちないよう、手元で先に見る
	const missing = missingTests(path.join(e2eDir, 'linux'), tests);
	if (missing.length > 0) fail(`テストがありません: ${missing.join('・')}`);

	const runner = await vmChecksRunner('linux', 'vm.sh').catch((error) =>
		fail(`${error.message}。yorozuya の vm-checks skill を置いてください`)
	);
	const image = `weblav-${vm}`;
	const disks = process.env.VM_CHECKS_DIR ?? path.join(os.homedir(), 'VMs', 'vm-checks');
	if (!existsSync(path.join(disks, image, 'disk.qcow2'))) {
		const setup = path.join(e2eDir, 'vm-setup', `${vm.startsWith('ubuntu') ? 'ubuntu' : vm}.sh`);
		fail(
			`VM ${image} がありません。先に作ってください (e2e/README.md「Linux の確認」): ` +
				`${runner} create ${image} --os ${vm} --setup ${setup}`
		);
	}

	// 相対パスは、どこから呼んでもリポジトリの直下から読む
	const deb = debArg ? path.resolve(repoRoot, debArg) : await ciDeb();
	const debName = path.basename(deb);
	if (!/^weblav_.+_amd64\.deb$/.test(debName))
		fail(`.deb の名前が weblav_<版>_amd64.deb ではありません: ${debName}`);
	log(`配る .deb: ${deb}`);
	await makeMedia().catch((error) => fail(error.message));

	// 前の回の材料を残さない。VM が起きずに終わったときも、前の回のものと取り違えないため
	await fs.rm(failureDir, { recursive: true, force: true });
	await fs.mkdir(failureDir, { recursive: true });

	const out = await runOutDir(vm, 'linux-check');
	// 流し手は、端末の Ctrl+C が直に届かないよう、自分のプロセスグループで動かす。Ctrl+C は、テストを回している間は
	// VM の中のテストを止める合図としてこちらの --in-vm に送り (その後片付けを待つ)、それより前と後は流し手に送る
	// (流し手は VM を止めて鍵を外して終わる)
	const child = spawn(
		'bash',
		[
			runner,
			'run',
			image,
			'--minutes',
			String(MINUTES),
			'--out',
			out,
			'--',
			process.execPath,
			import.meta.filename,
			'--in-vm',
			deb,
			...tests
		],
		{ stdio: ['ignore', 'inherit', 'inherit'], detached: true }
	);
	// 流し手が --in-vm で起こした、このスクリプト (流し手の直の子)。まだ無い・もう終わったときは null。
	// コマンド行の頭から合わせる。流し手の bash が分けた子 (コマンド行は流し手と同じで、後ろにこの引数を含む) に当てないため。
	// 上の spawn で -- の後に渡す引数の頭を変えたら、ここも合わせる
	const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
	const inVmCommand = `^${escape(process.execPath)} ${escape(import.meta.filename)} --in-vm `;
	const inVmPid = () => {
		try {
			const pid = Number(
				execFileSync('pgrep', ['-P', String(child.pid), '-f', inVmCommand], {
					encoding: 'utf8'
				}).split('\n')[0]
			);
			return Number.isInteger(pid) && pid > 0 ? pid : null;
		} catch {
			return null;
		}
	};
	process.on('SIGINT', () => {
		try {
			process.kill(inVmPid() ?? child.pid, 'SIGINT');
		} catch {
			// 送る前に終わった
		}
	});
	for (const signal of ['SIGTERM', 'SIGHUP'])
		process.on(signal, () => {
			try {
				process.kill(child.pid, signal);
			} catch {
				// 送る前に終わった
			}
		});
	const code = await new Promise((resolve) => {
		child.once('error', (error) => {
			console.error(`[linux-check-vm] 流し手を起動できません: ${error.message}`);
			resolve(1);
		});
		child.once('exit', (status) => resolve(status ?? 1));
	});
	log(`流し手の記録 (シリアルの出力・終わった時の画面): ${path.relative(repoRoot, out)}/`);
	process.exit(code);
}

async function git(...a) {
	return (await execFileAsync('git', a, { cwd: repoRoot })).stdout.trim();
}

/** `git diff` に渡す版の間で変わったファイルのうち、.deb に入るもの */
const changedFiles = (...revisions) =>
	gitFilesNeedingRebuild(['diff', '--name-only', '--no-renames', '-z', ...revisions]);

/**
 * release-linux の workflow が作った .deb のうち、.deb に入るファイルが今のコミットと同じ回の、いちばん新しいものを落として、
 * そのパスを返す (どのファイルが .deb に入るかは needsRebuild。入らないものだけを変えたコミットでは、前の回の .deb を使える)。当たる回が無ければ、作り方を書いて止まる。
 * .deb に入る変更をコミットしていなければ、.deb と食い違うので止まる
 */
async function ciDeb() {
	const dirty = [
		...(await changedFiles('HEAD')),
		...(await gitFilesNeedingRebuild(['ls-files', '--others', '--exclude-standard', '-z']))
	];
	if (dirty.length > 0) {
		fail(
			`コミットしていない変更があります (${dirty.slice(0, 3).join('、')}${dirty.length > 3 ? ' など' : ''})。` +
				'.deb はコミットから CI が作るので、コミットして push してから回してください'
		);
	}
	// FIX: `--status success` で絞らず、手元で選ぶ。GitHub の絞った一覧には、終わった回が絞らない一覧より数秒遅れて載り、
	// 作り終えた直後に回すと見つからないため。
	const { stdout } = await execFileAsync('gh', [
		'run',
		'list',
		'--workflow',
		WORKFLOW,
		'--json',
		'databaseId,headSha,conclusion',
		'--limit',
		'100'
	]);
	let found = null;
	for (const candidate of JSON.parse(stdout)) {
		if (candidate.conclusion !== 'success') continue;
		// 手元に無いコミット (ほかのブランチの回など) は比べられない
		const known = await git('cat-file', '-e', `${candidate.headSha}^{commit}`).then(
			() => true,
			() => false
		);
		if (!known) continue;
		const changed = await changedFiles(candidate.headSha, 'HEAD');
		if (changed.length === 0) {
			found = candidate;
			break;
		}
	}
	if (!found) {
		const branch = await git('rev-parse', '--abbrev-ref', 'HEAD');
		fail(
			`今のコミットと同じ中身の .deb を作った ${WORKFLOW} の回がありません。push してから ` +
				`gh workflow run ${WORKFLOW} --ref ${branch} で作り、終わってから回してください (作っている途中なら、終わるのを待つ)`
		);
	}
	const dir = path.join(repoRoot, 'target', 'linux-vm', found.headSha);
	const cached = (await fs.readdir(dir).catch(() => [])).find((name) => name.endsWith('.deb'));
	if (cached) return path.join(dir, cached);
	await fs.mkdir(dir, { recursive: true });
	log(`${WORKFLOW} の回 ${found.databaseId} (${found.headSha.slice(0, 8)}) の .deb を落とします`);
	await execFileAsync('gh', [
		'run',
		'download',
		String(found.databaseId),
		'--name',
		'deb',
		'--dir',
		dir
	]);
	const name = (await fs.readdir(dir)).find((n) => n.endsWith('.deb'));
	if (!name) fail(`回 ${found.databaseId} の成果物に .deb がありません`);
	return path.join(dir, name);
}

// ---- 流し手の中: VM が起きてから、.deb を入れてテストを回す ----

async function inVm(deb, tests) {
	// 流し手が渡す。VM_SH ssh・screenshot は、VM_NAME の動いている VM につなぐ
	const { VM_SH, VM_NAME, VM_OS } = process.env;
	if (!VM_SH || !VM_NAME || !VM_OS)
		fail('--in-vm は vm-checks の流し手 (vm.sh run) から呼んでください');
	const debName = path.basename(deb);
	const version = debName.match(/^weblav_(.+)_amd64\.deb$/)[1];

	/** 標準出力とエラーをそのまま流して動かし、終了コードを返す。`input` は標準入力に流すストリーム */
	function run(command, commandArgs, input) {
		return new Promise((resolve, reject) => {
			const child = spawn(command, commandArgs, {
				stdio: [input ? 'pipe' : 'ignore', 'inherit', 'inherit']
			});
			child.once('error', reject);
			child.once('exit', (code) => resolve(code ?? 1));
			if (input) {
				// 相手が読み切る前に終わると書き込みが落ちる。その落ち方は終了コードで見るので、ここでは拾うだけにする
				child.stdin.on('error', () => {});
				input.pipe(child.stdin);
			}
		});
	}

	const ssh = (command, input) => run(VM_SH, ['ssh', VM_NAME, command], input);

	/**
	 * VM の中で .deb を入れるコマンド。イメージは作ってから長く使うので、依存を引く前にパッケージの一覧を新しくする。
	 * 入れた後、実行ファイルが読む共有ライブラリが揃っているかを見る
	 */
	function installCommand() {
		const ldd = `if ldd /usr/bin/weblav | grep 'not found'; then echo '共有ライブラリが足りません' >&2; exit 1; fi`;
		if (VM_OS.startsWith('ubuntu')) {
			// 一覧を新しくできなくても (一時的につながらないなど)、手元の一覧で入るならそのまま入れる。入らなければ install が落ちる
			return `set -e; sudo apt-get update -qq || true; sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --reinstall /tmp/weblav-deb/${debName}; ${ldd}`;
		}
		// AUR に出す PKGBUILD を、この .deb を指すように埋めて作る (release-linux.yml の aur と同じ)
		return [
			'set -e',
			'cd /tmp/weblav-deb',
			`sed -e "s/@VERSION@/${version}/" -e "s/@SHA256_DEB@/$(sha256sum ${debName} | cut -d' ' -f1)/" PKGBUILD.in > PKGBUILD`,
			'makepkg --force --nodeps',
			// 依存を引けなければ (一覧が古く、落とす先が消えているなど)、全体を上げてから入れ直す。Arch は一覧だけを
			// 新しくする入れ方 (-Sy) を許さない。毎回は上げない。動いているデスクトップの部品が入れ替わり、確認を乱すため
			'sudo pacman -U --noconfirm weblav-bin-*.pkg.tar.zst || { sudo pacman -Syu --noconfirm && sudo pacman -U --noconfirm weblav-bin-*.pkg.tar.zst; }',
			ldd
		].join('; ');
	}

	/**
	 * 手元で tar に固めて、VM の中の `command` (標準入力から展開する) に流す。どちらかが落ちたら `failure` で投げる。
	 * 手元の tar が途中で落ちても、VM の側は短い入力を受けて正常に終わることがあるので、両方の終わり方を見る
	 */
	async function sendTar(tarArgs, command, failure) {
		const child = spawn('tar', tarArgs, { cwd: repoRoot, stdio: ['ignore', 'pipe', 'inherit'] });
		const packed = new Promise((resolve) => {
			child.once('error', () => resolve(1));
			child.once('exit', (code) => resolve(code ?? 1));
		});
		const [remote, local] = await Promise.all([ssh(command, child.stdout), packed]);
		if (remote !== 0 || local !== 0) throw new Error(failure);
	}

	/**
	 * VM の外から画面を撮る。QEMU が応えないときに止まり続けないよう、15 秒で区切ってまとめて止める
	 * (VM の中は 20 秒で先へ進む)
	 */
	function screenshot(file) {
		return new Promise((resolve, reject) => {
			const child = spawn(VM_SH, ['screenshot', VM_NAME, file], {
				stdio: ['ignore', 'ignore', 'pipe'],
				detached: true
			});
			let stderr = '';
			child.stderr.on('data', (chunk) => (stderr += chunk));
			let timedOut = false;
			const timer = setTimeout(() => {
				timedOut = true;
				try {
					process.kill(-child.pid, 'SIGKILL');
				} catch {
					// 止める前に終わった
				}
			}, 15_000);
			child.once('error', (error) => {
				clearTimeout(timer);
				reject(new Error(`VM の画面を撮れません: ${error.message}`));
			});
			child.once('close', (code, signal) => {
				clearTimeout(timer);
				if (code === 0) resolve();
				else
					reject(
						new Error(
							`VM の画面を撮れません: ${timedOut ? '15 秒たっても撮れない' : stderr.trim() || signal || code}`
						)
					);
			});
		});
	}

	/** 回している、VM の中のテストの ssh。3度目の Ctrl+C で止める */
	let testsChild;

	/** テストの出力をそのまま流し、画面の要求を順に処理する */
	async function runTests(command) {
		let pending = Promise.resolve();
		let partial = '';
		const decoder = new StringDecoder('utf8');
		const marker = '@@weblav-e2e-screenshot ';
		const handle = (line) => {
			const index = line.indexOf(marker);
			if (index < 0) return;
			const rel = line.slice(index + marker.length).trim();
			pending = pending
				.then(async () => {
					if (!rel || path.isAbsolute(rel) || rel.split(/[\\/]/).includes('..'))
						throw new Error(`画面の保存先が不正です: ${rel}`);
					const dir = path.join(failureDir, rel);
					await fs.mkdir(dir, { recursive: true });
					try {
						await screenshot(path.join(dir, 'screen.png'));
					} catch (error) {
						await fs.writeFile(path.join(dir, 'screen-error.txt'), `${error.message}\n`);
						throw error;
					} finally {
						// 撮れなくても、VM の中で待っている失敗の記録を先へ進める
						if ((await ssh(`touch ~/weblav/e2e/failures/linux/${quote(rel)}/.screen-done`)) !== 0)
							console.error('[linux-check-vm] 画面を撮り終えたことを VM に伝えられません');
					}
				})
				.catch((error) => console.error(`[linux-check-vm] ${error.message}`));
		};
		const code = await new Promise((resolve, reject) => {
			// ssh を切っても VM の中のテストは止まらないので、止める合図は VM の中のテストへ直に送り、
			// その後片付けが終わって ssh が閉じるのを待つ。3度目の Ctrl+C でまとめて止められるよう、グループを分ける
			const child = spawn(VM_SH, ['ssh', VM_NAME, command], {
				stdio: ['ignore', 'pipe', 'inherit'],
				detached: true
			});
			testsChild = child;
			child.stdout.on('data', (chunk) => {
				process.stdout.write(chunk);
				partial += decoder.write(chunk);
				const lines = partial.split('\n');
				partial = lines.pop();
				for (const line of lines) handle(line);
			});
			child.once('error', (error) => {
				testsChild = undefined;
				reject(error);
			});
			child.once('close', (status) => {
				testsChild = undefined;
				resolve(status ?? 1);
			});
		});
		partial += decoder.end();
		if (partial) handle(partial);
		await pending;
		return code;
	}

	async function collectFailures() {
		if ((await ssh('test -d ~/weblav/e2e/failures/linux')) !== 0) return;
		const remote = spawn(VM_SH, ['ssh', VM_NAME, 'tar -c -C ~/weblav/e2e/failures linux'], {
			stdio: ['ignore', 'pipe', 'inherit']
		});
		const local = spawn('tar', ['-x', '-C', path.join(e2eDir, 'failures')], {
			stdio: ['pipe', 'ignore', 'inherit']
		});
		const result = (child) =>
			new Promise((resolve) => {
				child.once('error', () => resolve(1));
				child.once('close', (code) => resolve(code ?? 1));
			});
		const results = [result(remote), result(local)];
		local.stdin.on('error', () => {});
		remote.stdout.pipe(local.stdin);
		if ((await Promise.all(results)).some((code) => code !== 0))
			throw new Error('失敗の記録を VM から写せませんでした');
		if ((await fs.readdir(failureDir)).length) log('失敗の記録: e2e/failures/linux/');
	}

	/**
	 * 落ちたときの VM のセッションの記録を、流し手の記録と同じ場所に残す。手元の e2e/failures/linux は次の回が消すため。
	 * まとめて落ちたときに、GNOME が起動の失敗でトレイの拡張を切ったのか、ほかの部品が落ちたのかを、起動からの
	 * ジャーナルと拡張の状態で見分ける (各テストの材料のジャーナルは、終わりの300行だけで起動の頃を含まない)
	 */
	async function saveSessionRecord() {
		const command = [
			'echo "== extensions"; gnome-extensions list --details',
			'echo "== shell settings"; gsettings list-recursively org.gnome.shell',
			'echo "== failed units"; systemctl --user --failed --no-pager; systemctl --failed --no-pager',
			'echo "== crashes"; ls -l /var/crash; coredumpctl list --no-pager',
			'echo "== journal"; sudo journalctl -b --no-pager -o short-precise'
		].join('; ');
		try {
			// 入っていないコマンド (Hyprland の VM の gnome-extensions など) は、その旨がファイルに残る。応えない VM で止まらないよう
			// 区切り、区切ったときも、そこまでに取れた分を残す
			const { stdout } = await execFileAsync(
				VM_SH,
				['ssh', VM_NAME, `{ ${command}; } 2>&1; true`],
				{ timeout: 60_000, maxBuffer: 256 * 1024 * 1024 }
			).catch((error) => {
				if (!error.stdout) throw error;
				console.error(`[linux-check-vm] セッションの記録が途中で切れました: ${error.message}`);
				return error;
			});
			await fs.writeFile(path.join(process.env.VM_OUT_DIR, 'session.txt'), stdout);
		} catch (error) {
			console.error(`[linux-check-vm] セッションの記録を残せません: ${error.message}`);
		}
	}

	let copied = false;
	// Ctrl+C は、手元の linux-vm-run.mjs が流し手の子からこちらを探して送る (onHost の inVmPid)。テストを回すより前は、そのまま終わる (流し手が VM を止める)。
	// テストを回している間は、VM の中のテストに止める合図を送る (2度目は VM の中のテストの入口 run-files.mjs が強制的に止める)。
	// VM が応えずに ssh が閉じないときのため、3度目で手元の ssh を止める。回し終えて材料を写している間は、写し終えるのを
	// 待ち、3度目で写すのをやめて終わる
	let interrupts = 0;
	process.on('SIGINT', () => {
		if (!copied) process.exit(130);
		if (!testsChild) {
			if (++interrupts >= 3) process.exit(130);
			return;
		}
		if (++interrupts >= 3) {
			try {
				process.kill(-testsChild.pid, 'SIGKILL');
			} catch {
				// 止める前に終わった
			}
			return;
		}
		// VM が応えないときに残らないよう、10 秒で止める
		const sender = spawn(VM_SH, ['ssh', VM_NAME, "pkill -INT -f '^node linux-run.mjs'"], {
			stdio: 'ignore'
		});
		const timer = setTimeout(() => sender.kill('SIGKILL'), 10_000);
		const report = (reason) =>
			console.error(`[linux-check-vm] VM の中のテストに止める合図を送れません: ${reason}`);
		sender.once('error', (error) => {
			clearTimeout(timer);
			report(error.message);
		});
		sender.once('close', (code, signal) => {
			clearTimeout(timer);
			// pkill の 1 は当たるものが無いこと。テストの ssh が閉じた後なら、もう終わっているので知らせない
			if (code === 0 || (code === 1 && !testsChild)) return;
			report(
				code === 1 ? 'VM の中のテストがまだ始まっていません' : (signal ?? `終了コード ${code}`)
			);
		});
	});

	let code = 1;
	try {
		log(`配る .deb を入れます: ${debName}`);
		await sendTar(
			[
				'-c',
				'-C',
				path.dirname(deb),
				debName,
				'-C',
				path.join(repoRoot, 'packaging', 'aur'),
				'PKGBUILD.in'
			],
			'rm -rf /tmp/weblav-deb && mkdir -p /tmp/weblav-deb && tar -x -C /tmp/weblav-deb',
			'.deb を VM に写せませんでした'
		);
		if ((await ssh(installCommand())) !== 0) throw new Error('.deb を VM に入れられませんでした');
		// 確かめの仕組みを写す
		await sendTar(
			['-c', ...LOCAL_ONLY_DIRS.map((dir) => `--exclude=e2e/${dir}`), 'e2e', MEDIA],
			'rm -rf ~/weblav && mkdir -p ~/weblav && tar -x -C ~/weblav',
			'確かめの仕組みを VM に写せませんでした'
		);
		copied = true;
		code = await runTests(
			`cd ~/weblav/e2e && WEBLAV_E2E_SCREEN_BRIDGE=1 node linux-run.mjs ${tests.map(quote).join(' ')}`
		);
	} catch (error) {
		console.error(`[linux-check-vm] ${error.message}`);
	}
	if (copied) {
		// 記録を残して材料を写す間の Ctrl+C は、テストの間に押した分と別に数える
		interrupts = 0;
		if (code !== 0) await saveSessionRecord();
		try {
			await collectFailures();
		} catch (error) {
			console.error(`[linux-check-vm] ${error.message}`);
			code = 1;
		}
	}
	process.exit(code);
}

// 関数の外の定数 (VMS など) が揃ってから始める
if (process.argv[2] === '--in-vm') await inVm(process.argv[3], process.argv.slice(4));
else await onHost(process.argv.slice(2));
