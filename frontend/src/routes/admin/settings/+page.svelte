<script lang="ts">
	import { isWindowSession } from '#lib/window-session.ts';
	import { onDestroy, untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { refreshAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { client } from '#lib/api/client.ts';
	import { adminBackupHref, adminLogsHref } from '#lib/api/urls.ts';
	import { backupRestoring } from '#lib/backup-restoring.ts';
	import { startDownload } from '#lib/download.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
	import { gotoWithoutLeaveConfirm } from '#lib/leave-confirm.ts';
	import { LeaveGuard } from '#lib/leave-guard.svelte.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import { fetchOrNull } from '#lib/api/load.ts';
	import { addressWithPort } from '#lib/share-url.ts';
	import { keepToastForReload } from '#lib/toast-after-reload.ts';
	import { canAddRoots } from '#lib/root-location.ts';
	import * as m from '#lib/paraglide/messages.js';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { Switch } from '#lib/components/ui/switch/index.ts';
	import ComputerSection from '#lib/components/computer-section.svelte';
	import BackupRestore from '#lib/components/backup-restore.svelte';
	import AboutSection from '#lib/components/about-section.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import LeaveConfirmDialog from '#lib/components/leave-confirm-dialog.svelte';
	import SettingIntegerRow from '#lib/components/setting-integer-row.svelte';
	import PatternField from '#lib/components/pattern-field.svelte';
	import type { components } from '#lib/api/schema.js';
	import type { PageProps } from './$types';
	import {
		sectionHeadingClass,
		adminPageClass,
		adminPageHeaderClass,
		pageHeadingTextClass,
		saveRowClass,
		sectionCardClass,
		sectionGridClass
	} from '#lib/page-layout.ts';
	import { masonry } from '#lib/masonry.ts';

	let { data }: PageProps = $props();

	// サーバーの上限 (`src/api/site_settings.rs` の `MAX_CHARS`) と揃える。
	const MAX_LENGTH = 100;
	// サーバーの範囲 (`src/api/server_settings.rs`) と揃える。
	const MAX_PORT = 65535;
	const MAX_UPLOAD_MAX_SIZE_MB = 100 * 1024;
	const MAX_SESSION_EXPIRY_DAYS = 3650;
	// サーバーの上限 (`src/api/password_policy.rs` の `MAX_PASSWORD_MIN_LENGTH`) と揃える。
	const MAX_PASSWORD_MIN_LENGTH = 64;

	// 保存後は応答の値で入れ直すので、読み込みは初回だけでよい。
	let siteName = $state(untrack(() => data.settings.siteName));
	let homeHeading = $state(untrack(() => data.settings.homeHeading));
	const siteDirty = new FormDirtyState(() => ({ siteName, homeHeading }));
	siteDirty.markPristine();

	// 取れなかったとき (null) は、区画に理由だけを出す。下の 0 は使われない。
	const passwordPolicy = untrack(() => data.passwordPolicy);
	let passwordMinLength = $state(untrack(() => passwordPolicy?.passwordMinLength ?? 0));
	let passwordMinLengthRow = $state<SettingIntegerRow>();
	const passwordDirty = new FormDirtyState(() => ({
		passwordMinLength,
		unsettled: passwordMinLengthRow?.isUnsettled() ?? false
	}));
	passwordDirty.markPristine();

	// 取れなかったとき (null) は、区画に理由だけを出して入力欄を出さない。下の 0 は使われない。
	let server = $state(untrack(() => data.serverSettings));
	let port = $state(untrack(() => server?.saved.port ?? 0));
	// 上限なし (null) は欄では 0 と見せる (→ docs/ui.md「UI 全般」のサーバーの区画)。
	let uploadMaxSizeMb = $state(untrack(() => server?.saved.uploadMaxSizeMb ?? 0));
	// 送る値。上限なしなら null。
	let uploadCap = $derived(uploadMaxSizeMb === 0 ? null : uploadMaxSizeMb);
	let sessionExpiryDays = $state(untrack(() => server?.saved.sessionExpiryDays ?? 0));

	// 既定の値に戻しただけでは保存されないので、保存していない変更があることを保存ボタンの横に出す。
	// 欄を空にしただけでは値が変わらないので、欄の文字が値と違うことも変更に数える。
	let portRow = $state<SettingIntegerRow>();
	let uploadRow = $state<SettingIntegerRow>();
	let sessionRow = $state<SettingIntegerRow>();
	const serverDirty = new FormDirtyState(() => ({
		port,
		uploadCap,
		sessionExpiryDays,
		portUnsettled: portRow?.isUnsettled() ?? false,
		uploadUnsettled: uploadRow?.isUnsettled() ?? false,
		sessionUnsettled: sessionRow?.isUnsettled() ?? false
	}));
	serverDirty.markPristine();

	// 表示しないもの。取れなかったとき (null) は、区画に理由だけを出す。
	let hidden = $state(untrack(() => data.hiddenSettings));
	// 見える範囲を広げられるので、共有の追加と同じくサーバーの PC から開いたときだけ変えられる (→ docs/folders.md「登録と削除」)。
	let canEditHidden = $derived(canAddRoots(page.url.hostname, page.data.user));
	let switchingHidden = $state(false);

	let logSettings = $state(untrack(() => data.logSettings));
	let switchingLog = $state(false);

	let savingSite = $state(false);
	let savingPassword = $state(false);
	let savingServer = $state(false);
	/** 復元の要求中か、戻せなかった設定の案内を出している。離れると、案内を読めないままログインへ送られる。 */
	let restoring = $state(false);

	const errorDialog = new ErrorDialogState();

	// 保存していない変更を、別の画面へ移って失わないようにする (コンテンツの編集ページと同じ)。
	// 保存中に押した移動は、保存が済んでから続ける。
	const dirty = () => siteDirty.dirty || passwordDirty.dirty || serverDirty.dirty;
	const anySaving = () => savingSite || savingPassword || savingServer || restoring;
	const leaveGuard = new LeaveGuard(dirty, anySaving);
	const resumeIfIdle = () => leaveGuard.resumeIfIdle(() => dirty() || errorDialog.open);

	async function handleSiteSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (savingSite) return;
		savingSite = true;

		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/site-settings', { body: { siteName, homeHeading } })
			);
			const saved = result?.data;
			if (saved) {
				// サーバーが前後の空白を落とすので、保存された値で入れ直す。
				siteName = saved.siteName;
				homeHeading = saved.homeHeading;
				siteDirty.markPristine();
				toast.success(m.admin_settings_saved_toast());
			}
		} finally {
			savingSite = false;
		}
		await resumeIfIdle();
	}

	async function handlePasswordSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (savingPassword || !passwordPolicy) return;
		savingPassword = true;

		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/password-policy', { body: { passwordMinLength } })
			);
			if (result?.data) {
				passwordMinLength = result.data.passwordMinLength;
				passwordDirty.markPristine();
				toast.success(
					m.common_section_saved_toast({ section: m.admin_settings_password_heading() })
				);
			}
		} finally {
			savingPassword = false;
		}
		await resumeIfIdle();
	}

	async function handleServerSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (savingServer) return;
		savingServer = true;

		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/server-settings', {
					body: { port, uploadMaxSizeMb: uploadCap, sessionExpiryDays }
				})
			);
			const saved = result?.data;
			if (saved) {
				server = saved;
				port = saved.saved.port;
				sessionExpiryDays = saved.saved.sessionExpiryDays;
				uploadMaxSizeMb = saved.saved.uploadMaxSizeMb ?? 0;
				serverDirty.markPristine();
				toast.success(m.common_section_saved_toast({ section: m.admin_settings_server_heading() }));
				// ポートを変えると、ずらして起動した知らせ (ヘッダーの下の帯) が終わる。
				if (page.data.user?.movedPort) await refreshAll();
			}
		} finally {
			savingServer = false;
		}
		await resumeIfIdle();
	}

	// 区画に保存ボタンを置かず、パターンは窓の「保存」で、隠し属性は切り替えたらすぐ送る。
	// 送るのは変えた方だけにし、応答もその項目だけを入れ直す (続けて変えたときに、もう一方を古い値へ戻さないため)。
	async function saveHiddenPatterns(patterns: string) {
		const result = await client.PUT('/api/v1/admin/hidden-settings', { body: { patterns } });
		if (hidden && result.data) hidden = { ...hidden, patterns: result.data.patterns };
		return result;
	}

	async function setWindowsHidden(windowsHidden: boolean) {
		if (switchingHidden) return;
		switchingHidden = true;

		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/hidden-settings', { body: { windowsHidden } })
			);
			const saved = result?.data;
			if (hidden && saved) hidden = { ...hidden, windowsHidden: saved.windowsHidden };
		} finally {
			switchingHidden = false;
		}
	}

	// 保存ボタンを置かず、切り替えたらすぐ送る。入力の途中が無く、1回の操作で値が決まるため。
	async function setVerbose(verbose: boolean) {
		if (!logSettings || switchingLog) return;
		switchingLog = true;

		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/log-settings', { body: { verbose } })
			);
			const saved = result?.data;
			if (saved) {
				logSettings = saved;
			}
		} finally {
			switchingLog = false;
		}
	}

	// ファイル名に作った日時を利用者の時刻で入れる。サーバーは名前を付けない (→ docs/access.md「バックアップとリストア」)。
	async function downloadBackup() {
		// ダウンロードはブラウザーが直接開くので、確かめ直しが要ると断られても画面では受けられない。
		// 確かめ直しは引換券を受け取るときに済ませる (→ docs/access.md「操作の前のパスワードの確認」)。
		const issued = await errorDialog.attempt(() => client.POST('/api/v1/admin/backup/ticket'));
		if (!issued?.data) return;
		const now = new Date();
		const pad = (n: number) => String(n).padStart(2, '0');
		const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`;
		startDownload(adminBackupHref(issued.data.ticket), `weblav-backup-${stamp}.zip`);
	}

	/** 戻すとポートが変わるときに、確認に出す新しいアドレス。 */
	let restoredAddress = $state<string | undefined>(undefined);

	async function stageBackup(body: FormData) {
		const result = await client.POST('/api/v1/admin/backup/restore/stage', {
			// openapi-fetch は FormData をそのまま送るが、生成された型はスキーマの形のままなので合わせる。
			body: body as unknown as components['schemas']['StageBackupRequest']
		});
		restoredAddress = undefined;
		const newPort = result.data?.newPort;
		if (newPort != null) {
			// 取れなければ、ポートの番号だけを出す。
			const connection = await fetchOrNull(client.GET('/api/v1/connection-info'));
			if (connection) restoredAddress = addressWithPort(page.url, connection, newPort);
		}
		return result;
	}

	async function restoreBackup(id: string) {
		backupRestoring.begin();
		restoring = true;
		let restored = false;
		let loggedOut = false;
		try {
			const result = await client.POST('/api/v1/admin/backup/restore', { body: { id } });
			restored = result.data !== undefined;
			loggedOut = result.response.status === 401;
			return result;
		} finally {
			// 復元できたら、案内を閉じてログインへ移るまで続ける。
			if (!restored) {
				backupRestoring.end();
				restoring = false;
				// 失敗の理由を読ませるため、止めた移動は続けない。ログインが切れていたときの、ログインへの移動だけは続ける。
				await leaveGuard.resumeAfterSave(() => !loggedOut);
			}
		}
	}
	onDestroy(() => backupRestoring.end());

	/** データは戻したが、戻せなかった設定があることの案内。閉じたらログインへ送る。 */
	let restoreNotice = $state<string | null>(null);

	async function handleRestored({
		unusablePort,
		settingsFailed
	}: components['schemas']['RestoreBackupResponse']) {
		if (settingsFailed) restoreNotice = m.backup_restored_settings_failed();
		else if (unusablePort != null)
			restoreNotice = m.backup_restored_port_unusable({ port: String(unusablePort) });
		else await leaveAfterRestore();
	}

	// 戻すとセッションが消える。アプリのウィンドウは、ページごと読み込み直して自動でログインし直す。
	async function leaveAfterRestore() {
		if (isWindowSession(page.data.user)) keepToastForReload(m.backup_restored_window_toast());
		else toast.success(m.backup_restored_toast());
		// 戻した後は書きかけの値に意味が無いので、離れるときの確認を出さない。
		await gotoWithoutLeaveConfirm(resolve('login'));
	}
</script>

<svelte:head>
	<title>{pageTitle(m.admin_settings_nav_title())}</title>
</svelte:head>

<div class={adminPageClass}>
	<div class={adminPageHeaderClass}>
		<h1 class={pageHeadingTextClass}>{m.admin_settings_nav_title()}</h1>
	</div>

	<!-- 区画はカードにし、広い幅では石垣に並べる (→ docs/ui.md「UI 全般」の「サイト設定の区画」)。
	     保存は区画ごと。 -->
	<div class={sectionGridClass} {@attach masonry}>
		{#if data.isComputer}
			<ComputerSection initial={data.computerSettings} />
		{/if}
		<form
			onsubmit={handleSiteSubmit}
			aria-labelledby="home-section-heading"
			class={sectionCardClass}
		>
			<h2 id="home-section-heading" class={sectionHeadingClass}>
				{m.admin_settings_home_section_heading()}
			</h2>
			<Field.FieldGroup>
				<Field.Field>
					<Field.FieldLabel for="site-name">{m.admin_settings_site_name_label()}</Field.FieldLabel>
					<Input id="site-name" bind:value={siteName} maxlength={MAX_LENGTH} />
				</Field.Field>
				<Field.Field>
					<Field.FieldLabel for="home-heading">
						{m.admin_settings_home_heading_label()}
					</Field.FieldLabel>
					<Input id="home-heading" bind:value={homeHeading} maxlength={MAX_LENGTH} />
				</Field.Field>
			</Field.FieldGroup>
			<div>
				<LoadingButton type="submit" loading={savingSite} disabled={!siteDirty.dirty}>
					{m.action_save()}
				</LoadingButton>
			</div>
		</form>

		<form
			onsubmit={handlePasswordSubmit}
			aria-labelledby="password-section-heading"
			class={sectionCardClass}
		>
			<h2 id="password-section-heading" class={sectionHeadingClass}>
				{m.admin_settings_password_heading()}
			</h2>
			{#if passwordPolicy}
				<Field.FieldGroup>
					<SettingIntegerRow
						id="password-min-length"
						label={m.admin_settings_password_min_length_label()}
						min={1}
						max={MAX_PASSWORD_MIN_LENGTH}
						unit={m.admin_settings_password_min_length_unit({ count: passwordMinLength })}
						defaultValue={passwordPolicy.defaultPasswordMinLength}
						bind:value={passwordMinLength}
						bind:this={passwordMinLengthRow}
					/>
				</Field.FieldGroup>
				<div>
					<LoadingButton type="submit" loading={savingPassword} disabled={!passwordDirty.dirty}>
						{m.action_save()}
					</LoadingButton>
				</div>
			{:else}
				<p class="text-sm text-destructive">{m.admin_settings_password_fetch_failed()}</p>
			{/if}
		</form>

		<form
			onsubmit={handleServerSubmit}
			aria-labelledby="server-section-heading"
			class={sectionCardClass}
		>
			<h2 id="server-section-heading" class={sectionHeadingClass}>
				{m.admin_settings_server_heading()}
			</h2>
			{#if server}
				<Field.FieldGroup>
					<SettingIntegerRow
						id="server-port"
						label={m.admin_settings_port_label()}
						min={1}
						max={MAX_PORT}
						defaultValue={server.defaults.port}
						bind:value={port}
						bind:this={portRow}
					>
						<Field.FieldDescription>{m.admin_settings_port_description()}</Field.FieldDescription>
						<!-- ずらして起動したことは、このコンピューターのウィンドウではヘッダーの下の帯に出ているので、重ねて書かない。 -->
						{#if
							server.saved.port !== server.runningPort &&
							page.data.user?.movedPort?.configured !== server.saved.port
						}
							<Field.FieldDescription>
								{m.admin_settings_running_port({ port: server.runningPort })}
							</Field.FieldDescription>
						{/if}
					</SettingIntegerRow>
					<SettingIntegerRow
						id="server-upload"
						label={m.admin_settings_upload_label()}
						min={0}
						max={MAX_UPLOAD_MAX_SIZE_MB}
						unit={m.admin_settings_upload_unit()}
						defaultValue={server.defaults.uploadMaxSizeMb ?? 0}
						bind:value={uploadMaxSizeMb}
						bind:this={uploadRow}
					>
						<Field.FieldDescription>
							{m.admin_settings_upload_description()}
						</Field.FieldDescription>
					</SettingIntegerRow>
					<SettingIntegerRow
						id="server-session"
						label={m.admin_settings_session_label()}
						min={0}
						max={MAX_SESSION_EXPIRY_DAYS}
						unit={m.admin_settings_session_unit({ count: sessionExpiryDays })}
						defaultValue={server.defaults.sessionExpiryDays}
						bind:value={sessionExpiryDays}
						bind:this={sessionRow}
					>
						<Field.FieldDescription>
							{m.admin_settings_session_description()}
						</Field.FieldDescription>
					</SettingIntegerRow>
				</Field.FieldGroup>
				<div class={saveRowClass}>
					<LoadingButton type="submit" loading={savingServer} disabled={!serverDirty.dirty}>
						{m.action_save()}
					</LoadingButton>
					{#if serverDirty.dirty}
						<p class="text-sm text-muted-foreground">{m.admin_settings_server_unsaved()}</p>
					{/if}
				</div>
			{:else}
				<p class="text-sm text-destructive">{data.serverSettingsError}</p>
			{/if}
		</form>

		<section aria-labelledby="hidden-section-heading" class={sectionCardClass}>
			<div class="flex flex-col gap-2">
				<h2 id="hidden-section-heading" class={sectionHeadingClass}>
					{m.not_shown_title()}
				</h2>
				<p class="text-sm text-muted-foreground">{m.admin_settings_hidden_description()}</p>
			</div>
			{#if hidden}
				<Field.FieldGroup>
					<Field.Field>
						<Field.FieldTitle>{m.admin_settings_hidden_fixed_label()}</Field.FieldTitle>
						<ul class="list-disc pl-5 text-sm">
							<li>{m.admin_settings_hidden_fixed_links()}</li>
							<li>{m.admin_settings_hidden_fixed_own()}</li>
						</ul>
					</Field.Field>
					<PatternField
						label={m.admin_settings_hidden_patterns_label()}
						help={m.admin_settings_hidden_patterns_help()}
						emptyText={m.common_none()}
						readonly={!canEditHidden}
						value={hidden.patterns}
						defaultPatterns={hidden.defaultPatterns}
						onsave={saveHiddenPatterns}
					/>
					{#if hidden.windowsHidden != null}
						<Field.Field orientation="horizontal" data-disabled={!canEditHidden || switchingHidden}>
							<Field.FieldLabel for="hidden-windows">
								{hidden.hiddenAttributeOs === 'macos'
									? m.admin_settings_hidden_macos_label()
									: m.admin_settings_hidden_windows_label()}
							</Field.FieldLabel>
							<Switch
								id="hidden-windows"
								bind:checked={() => hidden?.windowsHidden ?? true, (v) => setWindowsHidden(v)}
								disabled={!canEditHidden || switchingHidden}
							/>
						</Field.Field>
					{/if}
				</Field.FieldGroup>
				{#if !canEditHidden}
					<p class="text-sm text-muted-foreground">{m.not_shown_local_only()}</p>
				{/if}
			{:else}
				<p class="text-sm text-destructive">{m.admin_settings_hidden_fetch_failed()}</p>
			{/if}
		</section>

		<section aria-labelledby="log-section-heading" class={sectionCardClass}>
			<h2 id="log-section-heading" class={sectionHeadingClass}>
				{m.admin_settings_log_heading()}
			</h2>
			{#if logSettings}
				<Field.FieldGroup>
					<Field.Field orientation="horizontal" data-disabled={switchingLog}>
						<Field.FieldContent>
							<Field.FieldLabel for="log-verbose">
								{m.admin_settings_log_verbose_label()}
							</Field.FieldLabel>
							<Field.FieldDescription>
								{m.admin_settings_log_verbose_description()}
							</Field.FieldDescription>
						</Field.FieldContent>
						<Switch
							id="log-verbose"
							bind:checked={() => logSettings?.verbose ?? false, (v) => setVerbose(v)}
							disabled={switchingLog}
						/>
					</Field.Field>
					<Field.Field>
						{#if logSettings.fileOutput}
							<div>
								<!-- ファイルとして保存させる。開いた画面を離れずに済むよう download を付ける。 -->
								<Button variant="outline" href={adminLogsHref()} download>
									{m.admin_settings_log_download()}
								</Button>
							</div>
						{:else}
							<p class="text-sm text-muted-foreground">{m.admin_settings_log_stdout()}</p>
						{/if}
					</Field.Field>
				</Field.FieldGroup>
			{:else}
				<p class="text-sm text-destructive">{m.admin_settings_log_fetch_failed()}</p>
			{/if}
		</section>

		<section aria-labelledby="backup-section-heading" class={sectionCardClass}>
			<h2 id="backup-section-heading" class={sectionHeadingClass}>
				{m.backup_heading()}
			</h2>
			<div class="flex flex-col gap-2">
				<div>
					<Button variant="outline" onclick={downloadBackup}>{m.backup_download()}</Button>
				</div>
				<p class="text-sm text-muted-foreground">{m.backup_download_description()}</p>
			</div>
			<div class="flex flex-col gap-2">
				<BackupRestore stage={stageBackup} restore={restoreBackup} onrestored={handleRestored}>
					{#snippet confirmNote(newPort)}
						{#if newPort !== null}
							<span class="mb-2 block">
								{restoredAddress
									? m.backup_restore_confirm_address({
											port: String(newPort),
											address: restoredAddress
										})
									: m.backup_restore_confirm_port({ port: String(newPort) })}
							</span>
						{/if}
						{isWindowSession(page.data.user)
							? m.backup_restore_confirm_window_relogin()
							: m.backup_restore_confirm_relogin()}
					{/snippet}
				</BackupRestore>
			</div>
		</section>

		<!-- 版は問い合わせのときに読み上げてもらう。取れなければ区画ごと出さない (リンクだけ残しても用が足りないため)。 -->
		{#if data.health}
			<section aria-labelledby="about-section-heading" class={sectionCardClass}>
				<h2 id="about-section-heading" class={sectionHeadingClass}>
					{m.admin_settings_about_heading()}
				</h2>
				<AboutSection version={data.health.version} build={data.health.build ?? null} />
			</section>
		{/if}
	</div>
</div>

<ErrorDialog
	bind:open={
		() => restoreNotice !== null,
		(open) => {
			if (open || restoreNotice === null) return;
			restoreNotice = null;
			void leaveAfterRestore();
		}
	}
	title={m.backup_restored_partly_title()}
	message={restoreNotice ?? ''}
/>

<LeaveConfirmDialog
	guard={leaveGuard}
	ondiscard={() => {
		siteDirty.markPristine();
		passwordDirty.markPristine();
		serverDirty.markPristine();
	}}
/>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
