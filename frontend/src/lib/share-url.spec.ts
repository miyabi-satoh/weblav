import { describe, expect, it } from 'vitest';
import { addressWithPort, pickShareUrl, shareableUrls } from './share-url';

const connection = {
	mdnsHostname: 'teacher-pc.local',
	onAllInterfaces: true,
	port: 8080,
	previousPorts: [] as number[],
	lanAddresses: ['192.168.1.13']
};

describe('shareableUrls', () => {
	it('ほかの端末から開いているアドレスを先頭に、名前と IP のアドレスを続ける', () => {
		expect(
			shareableUrls(new URL('http://teacher-pc.local:8080/folders/3?path=a#x'), connection)
		).toEqual([
			'http://teacher-pc.local:8080/folders/3?path=a',
			'http://192.168.1.13:8080/folders/3?path=a'
		]);
	});

	it('切り替える前のポートで開いているときは、今のポートのアドレスにする', () => {
		const switched = { ...connection, previousPorts: [80, 8370] };
		for (const origin of ['http://192.168.1.13:8370', 'http://192.168.1.13']) {
			expect(shareableUrls(new URL(`${origin}/groups/2`), switched), origin).toEqual([
				'http://192.168.1.13:8080/groups/2',
				'http://teacher-pc.local:8080/groups/2'
			]);
		}
	});

	it('決まったアドレスだけで待ち受けていても、切り替える前のポートは渡さない', () => {
		const limited = {
			...connection,
			mdnsHostname: null,
			onAllInterfaces: false,
			previousPorts: [8370],
			lanAddresses: []
		};
		expect(shareableUrls(new URL('http://192.168.1.2:8370/groups/2'), limited)).toEqual([
			'http://192.168.1.2:8080/groups/2'
		]);
	});

	it('HTTPS の前段越しに開いているときは、そのアドレスだけ', () => {
		expect(shareableUrls(new URL('https://weblav.school.example/groups/2'), connection)).toEqual([
			'https://weblav.school.example/groups/2'
		]);
	});

	it('PC の前で開いているアドレスは、PC の名前と IP に置き換える', () => {
		for (const origin of ['http://localhost:5173', 'http://127.0.0.1:8080', 'http://[::1]:8080']) {
			expect(shareableUrls(new URL(`${origin}/archives/1?item=2`), connection), origin).toEqual([
				'http://teacher-pc.local:8080/archives/1?item=2',
				'http://192.168.1.13:8080/archives/1?item=2'
			]);
		}
	});

	it('PC の名前を読めなくても、IP で渡す', () => {
		expect(
			shareableUrls(new URL('http://localhost:8080/'), { ...connection, mdnsHostname: null })
		).toEqual(['http://192.168.1.13:8080/']);
	});

	it('ほかの端末から開けないときは、PC の前のアドレスを渡さない', () => {
		const local = new URL('http://localhost:8080/');
		expect(shareableUrls(local, undefined)).toEqual([]);
		expect(shareableUrls(local, { ...connection, mdnsHostname: null, lanAddresses: [] })).toEqual(
			[]
		);
	});
});

describe('pickShareUrl', () => {
	const urls = ['http://teacher-pc.local:8080/', 'http://192.168.1.13:8080/'];

	it('前に選んだホストのアドレスを、ポートが変わっていても選ぶ', () => {
		for (const stored of ['192.168.1.13:8080', '192.168.1.13:8370', '192.168.1.13']) {
			expect(pickShareUrl(urls, stored), stored).toBe('http://192.168.1.13:8080/');
		}
	});

	it('ホストが同じでポートだけ違うアドレスも、選んだほうにする', () => {
		const proxied = ['http://192.168.1.13/', 'http://192.168.1.13:8080/'];
		expect(pickShareUrl(proxied, '192.168.1.13:8080')).toBe('http://192.168.1.13:8080/');
	});

	it('前に選んだホストが無くなっていれば、先頭を選ぶ', () => {
		expect(pickShareUrl(urls, '192.168.1.99:8080')).toBe('http://teacher-pc.local:8080/');
		expect(pickShareUrl(urls, null)).toBe('http://teacher-pc.local:8080/');
		expect(pickShareUrl([], null)).toBeUndefined();
	});
});

describe('addressWithPort', () => {
	it('ポートを変えた後に、ほかの端末から開くアドレスを返す', () => {
		const address = (href: string, over = {}) =>
			addressWithPort(new URL(href), { ...connection, ...over }, 3100);

		expect(address('http://192.168.1.13:8080/admin/settings')).toBe('http://192.168.1.13:3100/');
		expect(address('http://localhost:8080/admin/settings')).toBe('http://teacher-pc.local:3100/');
		// ほかの端末に渡せるアドレスが無い。
		expect(
			address('http://localhost:8080/', { mdnsHostname: null, lanAddresses: [] })
		).toBeUndefined();
		// 前段のアドレスは、WebLAV のポートでは決まらない。
		expect(address('https://weblav.example.com/')).toBeUndefined();
		expect(address('http://weblav.example.com/')).toBeUndefined();
		expect(address('http://weblav.example.com:8000/')).toBeUndefined();
		// 切り替える前のポートで開いているときは、前段ではない。
		expect(address('http://192.168.1.13/', { previousPorts: [80] })).toBe(
			'http://192.168.1.13:3100/'
		);
	});
});
