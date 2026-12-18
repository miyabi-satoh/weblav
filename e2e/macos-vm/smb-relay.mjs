import net from 'node:net';

for (const host of ['127.0.0.1', '::1']) {
	const server = net.createServer((client) => {
		const upstream = net.connect(445, '127.0.0.1');
		client.pipe(upstream).pipe(client);
		client.on('error', () => upstream.destroy());
		upstream.on('error', () => client.destroy());
	});
	server.on('error', (error) => {
		console.error(`SMB relay ${host}: ${error.message}`);
		process.exit(1);
	});
	server.listen({ host, port: 10445, ipv6Only: host === '::1' });
}
