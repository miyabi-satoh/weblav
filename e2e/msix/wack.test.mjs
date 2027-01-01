import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import { waitFor } from '../lib/common.mjs';
import { WACK_EXIT_FILE, WACK_REPORT, WACK_TASK } from '../lib/msix-places.mjs';
import { runPowerShell } from '../lib/powershell.mjs';
import { defineScenarios } from '../lib/scenario.mjs';
import { platform } from '../lib/windows.mjs';

// 配る形の MSIX (`just msix` と同じ dist/weblav-v<版>.msix) を WACK (Windows App Certification Kit) にかけ、必須のテストが
// すべて通ることを見る (docs/distribution.md「MSIX (Windows)」の「実機での確認」)。WACK は管理者の権限が要るので、
// msix-vm/prepare.ps1 が登録した昇格したタスクで、WACK を入れて流す (msix-vm/wack.ps1。UAC の確かめの窓は出ない)。2〜3分かかる

/** 報告の XML のテストごとの結果 (名前・必須か・結果) */
function parseReport(xml) {
	return [...xml.matchAll(/<TEST\b([^>]*)>([\s\S]*?)<\/TEST>/g)].map(([, attrs, body]) => {
		const attr = (name) => new RegExp(`${name}="([^"]*)"`).exec(attrs)?.[1] ?? '';
		const result = /<RESULT>\s*(?:<!\[CDATA\[)?\s*(\w+)/.exec(body)?.[1] ?? '';
		return { name: attr('NAME'), optional: attr('OPTIONAL') === 'TRUE', result };
	});
}

const { scenario } = defineScenarios(platform);

scenario(
	'配る形の MSIX で、WACK の必須のテストがすべて通る',
	{ timeout: 12 * 60_000 },
	async () => {
		const out = process.env.VM_CHECKS_OUT;
		const report = path.join(out, WACK_REPORT);
		const exitFile = path.join(out, WACK_EXIT_FILE);
		// 再試行で、前の回の結果を読まない
		await fs.rm(report, { force: true });
		await fs.rm(exitFile, { force: true });
		await runPowerShell('Start-ScheduledTask -TaskName $args[0] -ErrorAction Stop', [WACK_TASK]);
		const exitCode = await waitFor(
			() => fs.readFile(exitFile, 'utf8').catch(() => null),
			(text) => text !== null,
			{ label: 'WACK が終わる (進み具合は wack-output.txt)', timeout: 11 * 60_000 }
		);
		const xml = await fs.readFile(report, 'utf8').catch(() => {
			throw new Error(
				`WACK の報告がありません (終了コード ${exitCode.trim()}。wack-output.txt を見る)`
			);
		});
		const tests = parseReport(xml);
		assert.ok(
			tests.some((t) => !t.optional),
			'報告に必須のテストがある'
		);
		const failed = tests.filter((t) => !t.optional && t.result !== 'PASS');
		assert.deepEqual(failed, [], `必須のテストが通らない (報告: ${WACK_REPORT})`);
	}
);
