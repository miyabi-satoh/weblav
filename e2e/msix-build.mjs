// `just msix-check-build` の中身。`just msix-check-vm` が VM に入れる、確かめ用の MSIX を2つの版で作る
import { buildTestPackages } from './lib/windows.mjs';

process.exitCode = await buildTestPackages();
