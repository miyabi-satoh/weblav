// macOS のローカルホスト名と mDNS の案内を確認する。
import assert from 'node:assert/strict';
import { platform, localHostName, quit, sleep } from '../lib/macos.mjs';
import { defineScenarios } from '../lib/scenario.mjs';

// 共有の QR コードの「共有するアドレス」に出す mDNS の名前 (src/mdns.rs)。WebLAV は名乗らず OS の名前を案内するだけなので、
// 起動し直しても OS が衝突とみなして名前を付け直さない

// mDNS の衝突は、名乗ってから数秒〜数十秒で見つかる
const SETTLE_MS = 30_000;

const { scenario } = defineScenarios(platform);

scenario(
	'案内する名前は OS のローカルホスト名で、起動し直して30秒たっても変わらない',
	async (ctx) => {
		let running;
		const before = await localHostName();
		running = await ctx.launch();
		const first = await running.api.json('GET', '/connection-info');
		assert.equal(first.mdnsHostname, `${before}.local`);

		await quit(running);
		running = await ctx.launch({ fresh: false });
		await sleep(SETTLE_MS);
		assert.equal(await localHostName(), before, 'OS のローカルホスト名が付け直されていない');
		const again = await running.api.json('GET', '/connection-info');
		assert.equal(again.mdnsHostname, `${before}.local`);
	}
);
