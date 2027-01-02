// 確かめ用の写真と動画。VM には ffmpeg が無いので、ホストで作って送る
import { execFile } from 'node:child_process';
import fs from 'node:fs/promises';
import path from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
const repoRoot = path.resolve(import.meta.dirname, '..', '..');
/** 置き場。リポジトリからのパスで、VM の中でも同じ場所に置く */
export const MEDIA = 'target/e2e-media';

/** 確かめ用のファイル (`photo.png`・`clip.mp4`) の、今の場所でのパス */
export const mediaFile = (name) => path.join(repoRoot, MEDIA, name);

export async function makeMedia() {
	await fs.mkdir(path.join(repoRoot, MEDIA), { recursive: true });
	const picture = ['-f', 'lavfi', '-i', 'testsrc=size=320x240:rate=10'];
	for (const [name, args] of [
		['photo.png', [...picture, '-frames:v', '1']],
		[
			'clip.mp4',
			[
				...picture,
				...['-f', 'lavfi', '-i', 'sine=frequency=440', '-t', '30'],
				...['-pix_fmt', 'yuv420p', '-c:v', 'libx264', '-c:a', 'aac']
			]
		]
	]) {
		const file = mediaFile(name);
		if (await fs.stat(file).catch(() => null)) continue;
		// 途中で止めたときに、書きかけを次の回が使わないよう、別の名前で作ってから置く
		const partial = mediaFile(`partial-${name}`);
		try {
			await execFileAsync('ffmpeg', ['-v', 'error', '-y', ...args, partial]);
		} catch (error) {
			if (error.code === 'ENOENT')
				throw new Error(
					'ffmpeg がありません。インストールしてください (macOS は brew install ffmpeg、Arch Linux は pacman -S ffmpeg)'
				);
			throw error;
		}
		await fs.rename(partial, file);
	}
}
