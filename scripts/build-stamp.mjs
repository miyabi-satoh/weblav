// ビルドを始めた時刻の印を置く。VM の確認の --no-build が、古いアプリで確認しないために見る (e2e/lib/build-freshness.mjs)。
//   node scripts/build-stamp.mjs start|finish <just のレシピ>
import { finishBuild, startBuild } from '../e2e/lib/build-freshness.mjs';

const [action, recipe] = process.argv.slice(2);
const run = { start: startBuild, finish: finishBuild }[action];
if (!run || !recipe) {
	console.error('使い方: node scripts/build-stamp.mjs start|finish <just のレシピ>');
	process.exit(2);
}
await run(recipe);
