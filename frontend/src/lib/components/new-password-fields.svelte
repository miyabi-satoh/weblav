<script lang="ts">
	import * as m from '#lib/paraglide/messages.js';
	import * as Field from '#lib/components/ui/field/index.ts';
	import PasswordInput from '#lib/components/password-input.svelte';
	import PasswordMinLengthHint from '#lib/components/password-min-length-hint.svelte';

	let {
		id,
		confirmId,
		label,
		confirmLabel,
		autocomplete = 'new-password',
		mismatch,
		useDefault = false,
		value = $bindable(),
		confirm = $bindable()
	}: {
		id: string;
		confirmId: string;
		label: string;
		confirmLabel: string;
		autocomplete?: 'new-password' | 'off';
		mismatch: boolean;
		useDefault?: boolean;
		value: string;
		confirm: string;
	} = $props();
</script>

<Field.Field>
	<Field.FieldLabel for={id} required>{label}</Field.FieldLabel>
	<PasswordInput {id} {autocomplete} bind:value required />
	<PasswordMinLengthHint {useDefault} />
</Field.Field>
<Field.Field data-invalid={mismatch}>
	<Field.FieldLabel for={confirmId} required>{confirmLabel}</Field.FieldLabel>
	<PasswordInput
		id={confirmId}
		{autocomplete}
		aria-invalid={mismatch}
		bind:value={confirm}
		required
	/>
	{#if mismatch}
		<Field.FieldError>{m.common_password_mismatch()}</Field.FieldError>
	{/if}
</Field.Field>
