import type { ReadonlyURL } from '$app/state';
import type { components } from '#lib/api/schema.js';

/**
 * 同じ PC の中だけで通じるホスト名。ほかの端末に渡すときは、PC の名前に置き換える。
 *
 * `#lib/loopback.ts` の `isLoopbackHost` とは別に持つ。あちらはサーバーの判定に揃えて `localhost` の名前だけを
 * 通す (DNS リバインディングと区別するため)。こちらはほかの端末から届かないアドレスを外すのが目的なので、
 * `*.localhost` のようにループバックに向く名前も広く含める。
 */
function isThisPcOnlyHost(hostname: string): boolean {
	const host = hostname.toLowerCase();
	return (
		host === 'localhost' ||
		host.endsWith('.localhost') ||
		host === '[::1]' ||
		/^127\.\d+\.\d+\.\d+$/.test(host)
	);
}

const DEFAULT_HTTP_PORT = 80;

/** ほかの端末から開くための、サーバーの名前とアドレス (`GET /api/v1/connection-info`)。 */
export type Connection = components['schemas']['ConnectionInfoResponse'];

/**
 * ほかの端末に渡せる、開いているページのアドレスの候補 (→ docs/ui.md「ページの共有」)。先頭が既定。
 * ほかの端末から開いているなら、そのアドレスはもう届くので先頭に置く (HTTPS の前段を置いた構成も含む)。
 * サーバーへ HTTP で直に届く開き方なら、PC の名前 (mDNS) と LAN の IP アドレスも、サーバーのポートで足す。
 * 名前を引けない端末へは IP で渡すため。HTTPS の前段越しに開いているときは、サーバーのポートへの直の
 * アドレスが前段と同じに届くとは限らないので足さない。
 * 切り替える前のポートで開いているときは、次の起動から開けなくなるので、今のポートのアドレスにして渡す。
 */
export function shareableUrls(current: ReadonlyURL, connection: Connection | undefined): string[] {
	const path = `${current.pathname}${current.search}`;
	const loopback = isThisPcOnlyHost(current.hostname);
	const retiring =
		current.protocol === 'http:' &&
		connection?.previousPorts.includes(Number(current.port || DEFAULT_HTTP_PORT));
	const origin = retiring ? `http://${current.hostname}:${connection?.port}` : current.origin;
	const urls = loopback ? [] : [`${origin}${path}`];
	if (!connection || (!loopback && current.protocol !== 'http:')) {
		return urls;
	}
	const hosts = [connection.mdnsHostname, ...connection.lanAddresses];
	for (const host of hosts) {
		if (!host) continue;
		const url = `${current.protocol}//${host}:${connection.port}${path}`;
		if (!urls.includes(url)) urls.push(url);
	}
	return urls;
}

/**
 * 待ち受けのポートを `port` に変えた後に、ほかの端末から開くアドレス。
 * 渡せるアドレスが無いか、前段 (リバースプロキシ) 越しに開いていて前段の側のアドレスしか分からないときは `undefined`。
 * HTTP の前段は、開いているページのポートが WebLAV のポートのどれでもないことで見分ける。
 */
export function addressWithPort(
	current: ReadonlyURL,
	connection: Connection,
	port: number
): string | undefined {
	if (current.protocol !== 'http:') return undefined;
	const ownPorts = [connection.port, ...connection.previousPorts];
	const currentPort = Number(current.port || DEFAULT_HTTP_PORT);
	if (!isThisPcOnlyHost(current.hostname) && !ownPorts.includes(currentPort)) return undefined;
	const changed = {
		...connection,
		port,
		previousPorts: ownPorts
	};
	return shareableUrls(new URL('/', current.href), changed)[0];
}

/**
 * 候補のうち、前に選んだホストのもの。ポートが変わっていれば、同じホストの今のポートのもの。無くなっていれば既定 (先頭)。候補が無ければ `undefined`。
 */
export function pickShareUrl(urls: string[], storedHost: string | null): string | undefined {
	const hostname = storedHost?.replace(/:\d+$/, '');
	return (
		urls.find((url) => new URL(url).host === storedHost) ??
		urls.find((url) => new URL(url).hostname === hostname) ??
		urls[0]
	);
}
