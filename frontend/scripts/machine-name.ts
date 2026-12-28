import os from 'node:os';

/** 測ったワーカーの数の表を引く、機械の名前 (→ DEVELOPMENT.md「e2e の並列の数」)。 */
export const machineName = (): string =>
	process.env.CI ? 'ci' : os.hostname().split('.')[0].toLowerCase();
