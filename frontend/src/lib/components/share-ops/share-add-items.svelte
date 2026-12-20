<script lang="ts">
	/** 見出しの⋮のメニューに並べる、共有の中のフォルダーに追加する項目 (→ docs/ui.md「共有の中の画面」)。 */
	import FolderPlusIcon from '@lucide/svelte/icons/folder-plus';
	import UploadIcon from '@lucide/svelte/icons/upload';
	import * as m from '#lib/paraglide/messages.js';
	import type { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';

	let { ops }: { ops: ShareOpsState } = $props();
</script>

<DropdownMenu.Item onSelect={() => ops.open({ kind: 'upload' })}>
	<UploadIcon />{m.shares_upload_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => ops.open({ kind: 'newFolder' })}>
	<FolderPlusIcon />{m.shares_new_folder_menu()}
</DropdownMenu.Item>
