<script lang="ts">
	/**
	 * サイト設定の区画「このコンピューター」。アプリを実行しているコンピューターのウィンドウにだけ出す
	 * (→ docs/ui.md「UI 全般」)。どの項目も、変えたらすぐ効かせる。
	 */
	import { untrack } from 'svelte';
	import { on } from 'svelte/events';
	import * as m from '#lib/paraglide/messages.js';
	import { client } from '#lib/api/client.ts';
	import { fetchOrNull } from '#lib/api/load.ts';
	import { backupRestoring } from '#lib/backup-restoring.ts';
	import type { components } from '#lib/api/schema.js';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { LatestRequest } from '#lib/latest-request.ts';
	import {
		sectionCardClass,
		sectionHeadingClass,
		settingFieldWidthClass,
		settingRowClass
	} from '#lib/page-layout.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import { Switch } from '#lib/components/ui/switch/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';

	type Settings = components['schemas']['ComputerSettings'];
	type Change = components['schemas']['ComputerSettingsChange'];

	/** `initial` が取れなかったとき (null) は、理由だけを出す。 */
	let { initial }: { initial: Settings | null } = $props();

	let settings = $state.raw(untrack(() => initial));
	let changing = $state(false);
	// 古い取り直しの応答が後から届いても新しい状態を上書きしないよう、変えるたび・取り直すたびに前の取り直しを過去のものにする。
	const refreshRequests = new LatestRequest();
	const errorDialog = new ErrorDialogState();

	const languages: Record<Settings['menuLanguage'], () => string> = {
		system: m.theme_system,
		// トレイのメニューと同じく、その言語の利用者が読めるように書く。
		ja: () => '日本語',
		en: () => 'English'
	};

	let loginItem = $derived(settings?.loginItem ?? null);
	let loginItemLocked = $derived(loginItem === 'on_locked' || loginItem === 'off_locked');
	let loginItemLabel = $derived(
		settings?.os === 'windows'
			? m.computer_settings_sign_in_item_label()
			: m.computer_settings_login_item_label()
	);

	async function change(body: Change) {
		if (changing) return;
		changing = true;
		refreshRequests.invalidate();
		try {
			const result = await errorDialog.attempt(() =>
				client.PATCH('/api/v1/app/settings', { body })
			);
			if (result?.data) settings = result.data;
		} finally {
			changing = false;
		}
	}

	// トレイや OS の設定で変えられたときに合わせる。変えている途中なら、その応答が今の状態を持ってくる。
	async function refresh() {
		// 復元でセッションが消えた後は取れない。復元でメニューの表示言語が変わると、その間にこの知らせが届く。
		if (changing || backupRestoring.active) return;
		const isCurrent = refreshRequests.begin();
		const latest = await fetchOrNull(client.GET('/api/v1/app/settings'));
		// 届かなければ、前の状態のまま出しておく。
		if (latest && isCurrent()) settings = latest;
	}

	$effect(() => on(window, 'weblav:settings-changed', () => void refresh()));
</script>

<svelte:window onfocus={refresh} />

<section aria-labelledby="computer-section-heading" class={sectionCardClass}>
	<h2 id="computer-section-heading" class={sectionHeadingClass}>
		{m.computer_settings_heading()}
	</h2>
	{#if settings}
		<Field.FieldGroup>
			{#if loginItem === 'needs_approval'}
				<Field.Field>
					<Field.FieldTitle>{loginItemLabel}</Field.FieldTitle>
					<Field.FieldDescription>
						{m.computer_settings_login_item_needs_approval()}
					</Field.FieldDescription>
					<div>
						<Button
							variant="outline"
							disabled={changing}
							onclick={() => change({ loginItem: true })}
						>
							{m.computer_settings_login_item_open_settings()}
						</Button>
					</div>
				</Field.Field>
			{:else if loginItem !== null}
				<Field.Field orientation="horizontal" data-disabled={changing || loginItemLocked}>
					<Field.FieldContent>
						<Field.FieldLabel for="computer-login-item">{loginItemLabel}</Field.FieldLabel>
						{#if loginItemLocked}
							<Field.FieldDescription>
								{loginItem === 'on_locked'
									? m.computer_settings_login_item_on_locked()
									: m.computer_settings_login_item_off_locked()}
							</Field.FieldDescription>
						{/if}
					</Field.FieldContent>
					<Switch
						id="computer-login-item"
						bind:checked={
							() => loginItem === 'on' || loginItem === 'on_locked',
							(on) => change({ loginItem: on })
						}
						disabled={changing || loginItemLocked}
					/>
				</Field.Field>
			{/if}
			<Field.Field>
				<div class={settingRowClass}>
					<Field.FieldLabel for="computer-menu-language">
						{m.computer_settings_menu_language_label()}
					</Field.FieldLabel>
					<Select.Root
						type="single"
						disabled={changing}
						bind:value={
							() => settings?.menuLanguage ?? 'system',
							(language) => change({ menuLanguage: language as Settings['menuLanguage'] })
						}
					>
						<Select.Trigger
							id="computer-menu-language"
							class={settingFieldWidthClass}
							aria-label={m.common_select_value_label({
								label: m.computer_settings_menu_language_label(),
								value: languages[settings.menuLanguage]()
							})}
						>
							{languages[settings.menuLanguage]()}
						</Select.Trigger>
						<Select.Content>
							{#each Object.entries(languages) as [value, label] (value)}
								<Select.Item {value}>{label()}</Select.Item>
							{/each}
						</Select.Content>
					</Select.Root>
				</div>
				<Field.FieldDescription>
					{m.computer_settings_menu_language_description()}
				</Field.FieldDescription>
			</Field.Field>
		</Field.FieldGroup>
	{:else}
		<p class="text-sm text-destructive">{m.computer_settings_fetch_failed()}</p>
	{/if}
</section>

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
