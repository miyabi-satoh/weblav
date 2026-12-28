// アクセシビリティ (AT-SPI) を読む atspi.py の呼び出し。
import { execFile, spawn } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
const ATSPI = path.join(import.meta.dirname, 'atspi.py');

/** atspi.py を `args` で流し、標準出力を返す。`options` は `execFile` のもの */
export async function atspi(args, options) {
	return (await execFileAsync('python3', [ATSPI, ...args], options)).stdout;
}

/** 読み取りを1つ、つないだままにするプロセスを起こす */
export function spawnAtspiHold() {
	return spawn('python3', [ATSPI, 'hold'], { stdio: 'ignore' });
}
