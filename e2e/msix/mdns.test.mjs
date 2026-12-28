import assert from 'node:assert/strict';
import os from 'node:os';
import { platform, quit, sleep } from '../lib/windows.mjs';
import { runPowerShell } from '../lib/powershell.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

// 共有の QR コードの「共有するアドレス」に出す mDNS の名前 (src/mdns.rs)。Windows はコンピューター名を小文字にして `.local` を付ける。
// WebLAV は名乗らず OS の名前を案内するだけなので、起動し直しても名前は変わらず、OS の mDNS で引ける

// mDNS の衝突は、名乗ってから数秒〜数十秒で見つかる
const SETTLE_MS = 30_000;

/** mDNS で引けた IPv4 のアドレス */
async function resolveMdns(name) {
	const stdout = await runPowerShell(
		`ConvertTo-Json -Compress -InputObject @(Resolve-DnsName -Name $args[0] -Type A -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress } | ForEach-Object { $_.IPAddress })`,
		[name]
	);
	return JSON.parse(stdout.trim() || '[]');
}

const { scenario } = defineScenarios(platform);

scenario(
	'案内する名前はコンピューター名に .local を付けたもので、起動し直して30秒たっても変わらず、mDNS で引ける',
	async (ctx) => {
		const expected = `${os.hostname().toLowerCase()}.local`;
		let running = await ctx.launch();
		const first = await running.api.json('GET', '/connection-info');
		assert.equal(first.mdnsHostname, expected);

		await quit(running);
		running = await ctx.launch({ fresh: false });
		await sleep(SETTLE_MS);
		const again = await running.api.json('GET', '/connection-info');
		assert.equal(again.mdnsHostname, expected);
		assert.ok((await resolveMdns(expected)).length > 0, `${expected} を mDNS で引ける`);
	}
);
