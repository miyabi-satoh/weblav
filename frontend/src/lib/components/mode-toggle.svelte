<script lang="ts">
	import MoonIcon from '@lucide/svelte/icons/moon';
	import SunIcon from '@lucide/svelte/icons/sun';
	import { setMode, userPrefersMode } from 'mode-watcher';
	import * as m from '#lib/paraglide/messages.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { headerIconActionClass } from '#lib/header-action.ts';
	import WithTooltip from '#lib/components/with-tooltip.svelte';
</script>

<DropdownMenu.Root>
	<WithTooltip label={m.theme_toggle_label()}>
		{#snippet child({ props })}
			<DropdownMenu.Trigger {...props} class={headerIconActionClass}>
				<SunIcon class="size-5 scale-100 rotate-0 transition-all dark:scale-0 dark:-rotate-90" />
				<MoonIcon
					class="absolute size-5 scale-0 rotate-90 transition-all dark:scale-100 dark:rotate-0"
				/>
				<span class="sr-only">{m.theme_toggle_label()}</span>
			</DropdownMenu.Trigger>
		{/snippet}
	</WithTooltip>
	<DropdownMenu.Content align="end">
		<DropdownMenu.RadioGroup bind:value={() => userPrefersMode.current, setMode}>
			<DropdownMenu.RadioItem value="light">{m.theme_light()}</DropdownMenu.RadioItem>
			<DropdownMenu.RadioItem value="dark">{m.theme_dark()}</DropdownMenu.RadioItem>
			<DropdownMenu.RadioItem value="system">{m.theme_system()}</DropdownMenu.RadioItem>
		</DropdownMenu.RadioGroup>
	</DropdownMenu.Content>
</DropdownMenu.Root>
