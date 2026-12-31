/** 応えを待つ上限。スリープしたコンピューターは、つながらないと分かるまで長くかかることがあるため。 */
const TIMEOUT_MS = 5000;

/** サーバーが応答するか。失敗した要求が、応答がなかったためか、ほかの理由かを分けるのに使う。 */
export async function serverResponds(): Promise<boolean> {
	try {
		await fetch('/api/v1/health', { cache: 'no-store', signal: AbortSignal.timeout(TIMEOUT_MS) });
		return true;
	} catch {
		return false;
	}
}
