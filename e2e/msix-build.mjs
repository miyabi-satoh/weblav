// `just msix-check-build` の中身。確かめ用の MSIX を2つの版で、WACK にかける配る形の MSIX (dist/。`just msix` と同じもの) を1つ作る
import { runInherited } from './lib/vm-runner.mjs';
import { buildTestPackages } from './lib/windows.mjs';

process.exitCode =
	(await buildTestPackages()) || (await runInherited('node', ['scripts/msix.mjs']));
