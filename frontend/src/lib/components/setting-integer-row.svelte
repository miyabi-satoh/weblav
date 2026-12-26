<script lang="ts">
	import type { Snippet } from 'svelte';
	import * as Field from '#lib/components/ui/field/index.ts';
	import IntegerInput from '#lib/components/integer-input.svelte';
	import SettingRowFooter from '#lib/components/setting-row-footer.svelte';
	import { settingFieldWidthClass, settingRowClass } from '#lib/page-layout.ts';

	/** サイト設定の、必ず入れる整数の欄の行。変えてある間だけ、既定の値へ戻すボタンを出す。 */
	type Props = {
		id: string;
		label: string;
		value: number;
		/** 戻すボタンで欄に入れる、既定の値。 */
		defaultValue: number;
		min: number;
		max: number;
		unit?: string;
		/** 説明。 */
		children?: Snippet;
	};

	let { id, label, value = $bindable(), defaultValue, min, max, unit, children }: Props = $props();

	let input = $state<IntegerInput>();

	/** 欄の文字が値と違うか (→ integer-input.svelte)。 */
	export function isUnsettled(): boolean {
		return input?.isUnsettled() ?? false;
	}

	// 戻すボタンは、戻すと消える。フォーカスが行き場を失わないよう、戻した入力欄へ移す。
	function reset() {
		input?.setValue(defaultValue);
		document.getElementById(id)?.focus();
	}
</script>

<Field.Field>
	<div class={settingRowClass}>
		<Field.FieldLabel for={id} required>{label}</Field.FieldLabel>
		<IntegerInput
			{id}
			class={settingFieldWidthClass}
			{min}
			{max}
			{unit}
			bind:value
			bind:this={input}
			required
		/>
	</div>
	<SettingRowFooter
		name={label}
		changed={value !== defaultValue || isUnsettled()}
		onreset={reset}
		{children}
	/>
</Field.Field>
