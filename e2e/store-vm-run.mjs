// `just store-check-vm <VM>` の入口。Smart App Control (SAC) がオンの Windows の VM に、Microsoft Store の版を入れて起動し、
// SAC に止められずに待ち受けることを見る (msix-vm/store-guest.ps1。→ e2e/README.md「Store の版の確認」)。
// Store の署名は Store から入れたときにしか付かないので、手元で作った MSIX では見られない。入れるのは公開中の版で、
// 手元のコミットの版ではない。記録は target/vm-checks/<VM>/<日時>-store-check/ に持ち帰る。
import path from 'node:path';
import { runInVm, runOutDir } from './lib/vm-runner.mjs';

const fail = (message, code = 1) => {
	console.error(`[store-check-vm] ${message}`);
	process.exit(code);
};
if (process.platform !== 'win32') fail('Windows で回してください');
const [vm, ...rest] = process.argv.slice(2);
if (!vm || rest.length > 0) fail('使い方: just store-check-vm <VM>', 2);

try {
	const out = await runOutDir(vm, 'store-check');
	const code = await runInVm({
		vm,
		guestScript: path.join(import.meta.dirname, 'msix-vm', 'store-guest.ps1'),
		out,
		// Store から落とす時間を含む
		minutes: 30
	});
	console.log(`[store-check-vm] 記録: ${out}`);
	process.exit(code);
} catch (error) {
	fail(error.message);
}
