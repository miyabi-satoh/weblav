import { noResponseMessage } from '#lib/api/errors.ts';

/** 応えを待つ上限。スリープしたコンピューターは、つながらないと分かるまで長くかかることがあるため。 */
const TIMEOUT_MS = 5000;

/** 応答を待つ上限まで待って、応答がなければ null。 */
async function health(): Promise<Response | null> {
	try {
		return await fetch('/api/v1/health', {
			cache: 'no-store',
			signal: AbortSignal.timeout(TIMEOUT_MS)
		});
	} catch {
		return null;
	}
}

/** サーバーが応答するか。失敗した要求が、応答がなかったためか、ほかの理由かを分けるのに使う。 */
export async function serverResponds(): Promise<boolean> {
	return (await health()) !== null;
}

/** WebLAV が動いているか。リバースプロキシだけが応答しているとき (502 など) は false。 */
export async function serverReady(): Promise<boolean> {
	return (await health())?.ok ?? false;
}

/** 読み込みに失敗したものの文言。サーバーの応答がなければ `message` でなく、接続を確認してもらう文言にする。 */
export async function loadFailureMessage(message: string): Promise<string> {
	return (await serverResponds()) ? message : noResponseMessage();
}
