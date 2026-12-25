// format-staged.mjs を、使い捨てのリポジトリでの実際の `git commit` で確かめる (`just test`)。
// フックは、git から直に呼ぶ形と、lefthook から呼ぶ形 (入っているときだけ) の両方で動かす。lefthook は pre-commit の間、
// 一部だけをステージしたファイルの変更を退避するので、直に呼ぶ形とは動きが違うため。

import assert from 'node:assert/strict';
import { execFile, spawnSync } from 'node:child_process';
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	unlinkSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { describe, test } from 'node:test';

/** oxfmt の入った node_modules。ほかのリポジトリに置くときは、ここを合わせる。 */
const NODE_MODULES = path.resolve(import.meta.dirname, '../frontend/node_modules');
const SCRIPT = path.resolve(import.meta.dirname, 'format-staged.mjs').replaceAll('\\', '/');

const COMMANDS = {
	'pre-commit': `node "${SCRIPT}" pre-commit --rustfmt 2024 --oxfmt web`,
	'post-commit': `node "${SCRIPT}" post-commit`
};

// フックの中や worktree から流しても、このリポジトリの git の状態と、個人の git の設定に左右されないようにする
const env = Object.fromEntries(
	Object.entries(process.env).filter(([name]) => !/^(GIT_|LEFTHOOK)/.test(name))
);
Object.assign(env, {
	GIT_CONFIG_GLOBAL: '/dev/null', // Windows でも git がこの名前を読み替える
	GIT_CONFIG_NOSYSTEM: '1',
	GIT_AUTHOR_NAME: 'test',
	GIT_AUTHOR_EMAIL: 'test@example.com',
	GIT_COMMITTER_NAME: 'test',
	GIT_COMMITTER_EMAIL: 'test@example.com'
});

const hasLefthook = spawnSync('lefthook', ['version'], { env }).status === 0;

/** 並べて流せるように、待つ間もほかのテストを進める。 */
function run(command, args, { cwd, input }) {
	return new Promise((resolve) => {
		const child = execFile(command, args, { cwd, env }, (error, stdout, stderr) =>
			resolve({ status: error ? (error.code ?? 1) : 0, stdout, stderr })
		);
		child.stdin.end(input);
	});
}

class Repo {
	constructor(dir) {
		this.dir = dir;
	}

	static async create(t, runner) {
		const dir = mkdtempSync(path.join(tmpdir(), 'format-staged-test-'));
		t.after(() => rmSync(dir, { recursive: true, force: true, maxRetries: 5 }));
		const repo = new Repo(dir);
		await repo.git('init', '-q', '-b', 'main');
		await repo.git('config', 'core.autocrlf', 'false');
		// 裏で動く掃除が、片付けとぶつからないようにする
		await repo.git('config', 'maintenance.auto', 'false');
		// 個人の rustfmt の設定を使わせない
		repo.write('rustfmt.toml', '');
		repo.write('.gitignore', 'node_modules\n');
		repo.write('web/package.json', '{}\n');
		repo.write(
			'web/.oxfmtrc.json',
			'{ "singleQuote": true, "ignorePatterns": ["/generated.js"] }\n'
		);
		repo.write('main.rs', 'mod sub;\n\nfn a() {}\n\nfn b() {}\n\nfn c() {}\n');
		// 整形の崩れたまま入っている、コミットに関係のないファイル
		repo.write('sub.rs', 'pub fn x(){}\n');
		symlinkSync(NODE_MODULES, path.join(dir, 'web/node_modules'), 'junction');
		await repo.git('add', '-A');
		await repo.git('commit', '-qm', 'base');
		await repo.installHooks(runner);
		return repo;
	}

	async installHooks(runner) {
		if (runner === 'lefthook') {
			const jobs = Object.entries(COMMANDS).map(
				([hook, command]) => `${hook}:\n  jobs:\n    - run: ${command}\n`
			);
			// 追跡しないファイルとして、git status に出さない
			writeFileSync(path.join(this.dir, '.git/info/exclude'), 'lefthook.yml\n');
			this.write('lefthook.yml', jobs.join(''));
			const installed = await run('lefthook', ['install'], { cwd: this.dir });
			assert.equal(installed.status, 0, installed.stderr);
			return;
		}
		for (const [hook, command] of Object.entries(COMMANDS)) {
			const file = path.join(this.dir, '.git/hooks', hook);
			mkdirSync(path.dirname(file), { recursive: true });
			writeFileSync(file, `#!/bin/sh\n${command}\n`);
			chmodSync(file, 0o755);
		}
	}

	tryGit(...args) {
		return run('git', args, { cwd: this.dir });
	}

	async git(...args) {
		const result = await this.tryGit(...args);
		assert.equal(result.status, 0, `git ${args.join(' ')}\n${result.stdout}${result.stderr}`);
		return result.stdout;
	}

	read(file) {
		return readFileSync(path.join(this.dir, file), 'utf8');
	}

	write(file, text) {
		mkdirSync(path.dirname(path.join(this.dir, file)), { recursive: true });
		writeFileSync(path.join(this.dir, file), text);
	}

	/** 作業フォルダのファイルの `from` を `to` に書き換える。 */
	edit(file, from, to) {
		const text = this.read(file);
		assert.ok(text.includes(from), `${file} に ${from} がない`);
		this.write(file, text.replace(from, to));
	}

	committed(file) {
		return this.git('show', `HEAD:${file}`);
	}

	status() {
		return this.git('-c', 'core.quotePath=false', 'status', '--short');
	}
}

for (const runner of ['git', 'lefthook']) {
	const skip = runner === 'lefthook' && !hasLefthook && 'lefthook が入っていない';
	describe(`${runner} からフックを呼ぶ`, { skip, concurrency: 4 }, () => {
		test('整形した内容をコミットし、作業フォルダも揃える', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn 新(){}');
			repo.write('web/日本語 名.ts', 'const a = "x"');
			// 改行が1つもないと、rustfmt は OS の改行を付ける。Windows でも LF でコミットする
			repo.write('改行なし.rs', 'fn a(){}');
			await repo.git('add', '-A');
			await repo.git('commit', '-qm', 'x');
			assert.equal(
				await repo.committed('main.rs'),
				'mod sub;\n\nfn a() {}\nfn 新() {}\n\nfn b() {}\n\nfn c() {}\n'
			);
			assert.equal(await repo.committed('web/日本語 名.ts'), "const a = 'x';\n");
			assert.equal(await repo.committed('改行なし.rs'), 'fn a() {}\n');
			assert.equal(await repo.status(), '');
			// `mod` でつながる、コミットに関係のないファイルには触れない
			assert.equal(repo.read('sub.rs'), 'pub fn x(){}\n');
		});

		test('整形で行が増えても、ステージしていない変更を元の場所に残す', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a() { b(); c(); let v = 1; let w = 2; }');
			await repo.git('add', 'main.rs');
			repo.edit('main.rs', 'fn c() {}', '// 途中\nfn c() {}');
			repo.edit('sub.rs', 'x', 'y');
			await repo.git('commit', '-qm', 'x');
			const formatted =
				'mod sub;\n\nfn a() {\n    b();\n    c();\n    let v = 1;\n    let w = 2;\n}\n\nfn b() {}\n\n';
			assert.equal(await repo.committed('main.rs'), `${formatted}fn c() {}\n`);
			assert.equal(repo.read('main.rs'), `${formatted}// 途中\nfn c() {}\n`);
			assert.equal(repo.read('sub.rs'), 'pub fn y(){}\n');
			assert.equal(await repo.status(), ' M main.rs\n M sub.rs\n');
		});

		test('整形する行にステージしていない変更が重なっても、コミットを通し、変更に触れない', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a(){ let v=1; }');
			await repo.git('add', 'main.rs');
			repo.edit('main.rs', 'let v=1;', 'let v=2;');
			const before = repo.read('main.rs');
			await repo.git('commit', '-qm', 'x');
			assert.match(await repo.committed('main.rs'), /fn a\(\) \{\n {4}let v = 1;\n\}/);
			assert.equal(repo.read('main.rs'), before);
			assert.equal(await repo.status(), ' M main.rs\n');
		});

		test('ファイルを指定したコミットで、整形前の内容をステージに残さず、ほかのステージに触れない', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.write('other.rs', 'fn o(){}\n');
			await repo.git('add', 'other.rs');
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await repo.git('commit', '-qm', 'x', '--', 'main.rs');
			assert.match(await repo.committed('main.rs'), /fn a\(\) \{\}\nfn d\(\) \{\}/);
			assert.equal(repo.read('main.rs'), await repo.committed('main.rs'));
			assert.equal(await repo.status(), 'A  other.rs\n');
			assert.equal(repo.read('other.rs'), 'fn o(){}\n');
		});

		test('commit -a でも整形する', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await repo.git('commit', '-qam', 'x');
			assert.match(await repo.committed('main.rs'), /fn a\(\) \{\}\nfn d\(\) \{\}/);
			assert.equal(await repo.status(), '');
		});

		test('途中でやめたコミットをやり直しても、作業フォルダが揃う', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await repo.git('add', 'main.rs');
			// メッセージが空なので、pre-commit の後で止まる
			assert.notEqual((await repo.tryGit('commit', '-qm', '')).status, 0);
			assert.match(repo.read('main.rs'), /fn d\(\)\{\}/);
			await repo.git('commit', '-qm', 'x');
			assert.match(await repo.committed('main.rs'), /fn d\(\) \{\}/);
			assert.equal(await repo.status(), '');
			assert.ok(!existsSync(path.join(repo.dir, '.git/format-staged.json')));
		});

		test('整形できないファイルは知らせてそのままコミットし、ほかは整形する', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.write('broken.rs', 'fn {\n');
			repo.write('web/broken.ts', 'const = ;\n');
			repo.write('web/ok.ts', 'const a = "x"\n');
			await repo.git('add', '-A');
			const result = await repo.tryGit('commit', '-qm', 'x');
			assert.equal(result.status, 0, result.stderr);
			const output = result.stdout + result.stderr;
			assert.match(output, /そのままコミットします: broken\.rs/);
			assert.match(output, /そのままコミットします: web\/broken\.ts/);
			assert.equal(await repo.committed('broken.rs'), 'fn {\n');
			assert.equal(await repo.committed('web/ok.ts'), "const a = 'x';\n");
			assert.equal(await repo.status(), '');
		});

		test('対象でないファイルと、設定で外したファイルは整形しない', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.write('outside.ts', 'const a = "x"\n');
			repo.write('web/generated.js', 'const a = "x"\n');
			repo.write('web/image.png', Buffer.from([0x89, 0x50, 0xff, 0x00]));
			await repo.git('add', '-A');
			const result = await repo.tryGit('commit', '-qm', 'x');
			assert.equal(result.status, 0, result.stderr);
			assert.doesNotMatch(result.stdout + result.stderr, /整形できない/);
			assert.equal(await repo.committed('outside.ts'), 'const a = "x"\n');
			assert.equal(await repo.committed('web/generated.js'), 'const a = "x"\n');
			assert.equal(await repo.status(), '');
		});

		test('衝突を解いたマージで、相手から来ただけのファイルは整形しない', async (t) => {
			const repo = await Repo.create(t, runner);
			// 整形していないコミットを、対象でない名前で作ってから名前を変える (フックを飛ばさずに用意する)
			await repo.git('switch', '-qc', 'other');
			repo.write('theirs.txt', 'fn t(){}\n');
			repo.edit('main.rs', 'fn a() {}', 'fn a1() {}');
			await repo.git('add', '-A');
			await repo.git('commit', '-qm', 'theirs');
			const blob = (await repo.git('rev-parse', 'HEAD:theirs.txt')).trim();
			const listing = await repo.git('ls-tree', 'HEAD');
			const { stdout: tree } = await run('git', ['mktree'], {
				cwd: repo.dir,
				input: `${listing}100644 blob ${blob}\ttheirs.rs\n`
			});
			const commit = await repo.git('commit-tree', tree.trim(), '-p', 'HEAD', '-m', 'x');
			await repo.git('reset', '-q', '--hard', commit.trim());
			await repo.git('switch', '-q', 'main');
			repo.edit('main.rs', 'fn a() {}', 'fn a2() {}');
			await repo.git('commit', '-qam', 'ours');
			assert.notEqual((await repo.tryGit('merge', '-q', 'other')).status, 0);
			repo.write('main.rs', 'mod sub;\n\nfn a3(){}\n');
			await repo.git('add', 'main.rs');
			await repo.git('commit', '-qm', 'merge');
			assert.equal(await repo.committed('main.rs'), 'mod sub;\n\nfn a3() {}\n');
			assert.equal(await repo.committed('theirs.rs'), 'fn t(){}\n');
			assert.equal(await repo.status(), '');
		});

		test('oxfmt が入っていなければ、知らせてそのままコミットする', async (t) => {
			const repo = await Repo.create(t, runner);
			unlinkSync(path.join(repo.dir, 'web/node_modules'));
			repo.write('web/a.ts', 'const a = "x"\n');
			await repo.git('add', '-A');
			const result = await repo.tryGit('commit', '-qm', 'x');
			assert.equal(result.status, 0, result.stderr);
			assert.match(result.stdout + result.stderr, /そのままコミットします: web\/a\.ts/);
			assert.equal(await repo.committed('web/a.ts'), 'const a = "x"\n');
		});

		test('改行が CRLF の作業フォルダでも、ステージしていない変更に整形を重ねる', async (t) => {
			const repo = await Repo.create(t, runner);
			await repo.git('config', 'core.autocrlf', 'true');
			repo.write('web/a.ts', 'const a = "x"\r\n\r\nf();\r\n\r\ng();\r\n');
			await repo.git('add', '-A');
			repo.edit('web/a.ts', 'g();', 'h();');
			await repo.git('commit', '-qm', 'x');
			assert.equal(await repo.committed('web/a.ts'), "const a = 'x';\n\nf();\n\ng();\n");
			assert.equal(repo.read('web/a.ts'), "const a = 'x';\r\n\r\nf();\r\n\r\nh();\r\n");
		});

		test('git add -N をしただけのファイルを、コミットに入れない', async (t) => {
			const repo = await Repo.create(t, runner);
			repo.write('later.rs', 'fn l(){}\n');
			await repo.git('add', '-N', 'later.rs');
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await repo.git('add', 'main.rs');
			await repo.git('commit', '-qm', 'x');
			assert.equal(await repo.git('ls-tree', '--name-only', 'HEAD', 'later.rs'), '');
			assert.equal(repo.read('later.rs'), 'fn l(){}\n');
			assert.equal(await repo.status(), ' A later.rs\n');
		});

		// Windows のファイルには実行権限が無い
		const noModes = process.platform === 'win32' && 'Windows';
		test('ステージしていない実行権限の変更を残す', { skip: noModes }, async (t) => {
			const repo = await Repo.create(t, runner);
			repo.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await repo.git('add', 'main.rs');
			chmodSync(path.join(repo.dir, 'main.rs'), 0o755);
			await repo.git('commit', '-qm', 'x');
			assert.equal(repo.read('main.rs'), await repo.committed('main.rs'));
			assert.match(await repo.git('diff', 'main.rs'), /^old mode 100644\nnew mode 100755$/m);
		});

		test('最初のコミットでも整形する', async (t) => {
			const repo = await Repo.create(t, runner);
			await repo.git('switch', '-q', '--orphan', 'fresh');
			repo.write('a.rs', 'fn a(){}\n');
			await repo.git('add', 'a.rs');
			await repo.git('commit', '-qm', 'x');
			assert.equal(await repo.committed('a.rs'), 'fn a() {}\n');
			assert.equal(repo.read('a.rs'), 'fn a() {}\n');
		});

		test('worktree のコミットでも整形し、元の作業フォルダに触れない', async (t) => {
			const repo = await Repo.create(t, runner);
			await repo.git('worktree', 'add', '-q', '-b', 'side', 'tree');
			const side = new Repo(path.join(repo.dir, 'tree'));
			if (runner === 'lefthook') side.write('lefthook.yml', repo.read('lefthook.yml'));
			side.edit('main.rs', 'fn a() {}', 'fn a(){}\nfn d(){}');
			await side.git('commit', '-qam', 'x');
			assert.match(await side.committed('main.rs'), /fn d\(\) \{\}/);
			assert.equal(await side.status(), '');
			assert.equal(await repo.status(), '?? tree/\n');
		});
	});
}
