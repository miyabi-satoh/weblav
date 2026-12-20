<script lang="ts">
	/** ホームの見出しの段の「追加」(→ docs/ui.md「UI 全般」)。種別を選ばせ、追加の窓を開く。 */
	import PlusIcon from '@lucide/svelte/icons/plus';
	import * as m from '#lib/paraglide/messages.js';
	import { buttonVariants } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import ContentAddDialog from '#lib/components/content-add-dialog.svelte';
	import ContentAddItems from '#lib/components/content-add-items.svelte';

	let addDialog = $state<ReturnType<typeof ContentAddDialog>>();
</script>

<DropdownMenu.Root>
	<DropdownMenu.Trigger class={[buttonVariants({ variant: 'outline' }), 'shrink-0']}>
		<PlusIcon data-icon="inline-start" />
		{m.action_add_menu()}
	</DropdownMenu.Trigger>
	<DropdownMenu.Content align="end">
		<ContentAddItems onSelect={(type) => addDialog?.openFor(type)} />
	</DropdownMenu.Content>
</DropdownMenu.Root>

<ContentAddDialog bind:this={addDialog} parentId={null} />
