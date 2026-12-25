<script lang="ts">
	/**
	 * サイト設定の区画「このコンピューター」。アプリを実行しているコンピューターのウィンドウにだけ出す
	 * (→ docs/ui.md「UI 全般」)。どの項目も、変えたらすぐ効かせる。
	 */
	import { untrack } from 'svelte';
	import { on } from 'svelte/events';
	import * as m from '#lib/paraglide/messages.js';
	import { client } from '#lib/api/client.ts';
	import type { components } from '#lib/api/schema.js';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { sectionCardClass, sectionHeadingClass } from '#lib/page-layout.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import { Switch } from '#lib/components/ui/switch/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';

	type Settings = components['schemas']['ComputerSettings'];
	type Change = components['schemas']['ComputerSettingsChange'];

	let {
		initial,
		movedPort
	}: {
		/** 取れなかったとき (null) は、理由だけを出す。 */
		initial: Settings | null;
		movedPort: components['schemas']['MovedPort'] | null;
	} = $props();

	let settings = $state.raw(untrack(() => initial));
	let changing = $state(false);
	// 変える前に始めた取り直しの古い応答で、変えた後の状態を上書きしないよう、変えるたびに進める。
	let revision = 0;
	const errorDialog = new ErrorDialogState();

	const languages: Record<Settings['menuLanguage'], () => string> = {
		system: m.theme_system,
		// トレイのメニューと同じく、その言語の利用者が読めるように書く。
		ja: () => '日本語',
		en: () => 'English'
	};
	const onCloseChoices: Record<Settings['onClose'], () => string> = {
		ask: m.computer_settings_on_close_ask,
		keep: m.computer_settings_on_close_keep,
		quit: m.computer_settings_on_close_quit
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
		revision += 1;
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
		if (changing) return;
		const started = revision;
		try {
			const { data } = await client.GET('/api/v1/app/settings');
			if (data && revision === started) settings = data;
		} catch {
			// 届かなければ、前の状態のまま出しておく。
		}
	}

	$effect(() => on(window, 'weblav:settings-changed', () => void refresh()));
</script>

<svelte:window onfocus={refresh} />

<section aria-labelledby="computer-section-heading" class={sectionCardClass}>
	<h2 id="computer-section-heading" class={sectionHeadingClass}>
		{m.computer_settings_heading()}
	</h2>
	{#if movedPort}
		<p class="text-sm">{m.computer_moved_port_notice(movedPort)}</p>
	{/if}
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
				<Field.FieldLabel for="computer-on-close">
					{m.computer_settings_on_close_label()}
				</Field.FieldLabel>
				<Select.Root
					type="single"
					disabled={changing}
					bind:value={
						() => settings?.onClose ?? 'ask',
						(onClose) => change({ onClose: onClose as Settings['onClose'] })
					}
				>
					<Select.Trigger
						id="computer-on-close"
						class="w-full"
						aria-label={m.common_select_value_label({
							label: m.computer_settings_on_close_label(),
							value: onCloseChoices[settings.onClose]()
						})}
					>
						{onCloseChoices[settings.onClose]()}
					</Select.Trigger>
					<Select.Content>
						{#each Object.entries(onCloseChoices) as [value, label] (value)}
							<Select.Item {value}>{label()}</Select.Item>
						{/each}
					</Select.Content>
				</Select.Root>
			</Field.Field>
			<Field.Field>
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
						class="w-full"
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
