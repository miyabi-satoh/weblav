<script lang="ts">
	/**
	 * 選んだいくつかへの操作のボタン (→ docs/ui.md「共有の中の画面」)。行の ⋮ と同じく、その人ができるものだけを出す。
	 * 何も選んでいない間は、押せない形で出す。選ぶと何ができるかを、選ぶ前に見せるため。
	 */
	import CopyIcon from '@lucide/svelte/icons/copy';
	import DownloadIcon from '@lucide/svelte/icons/download';
	import FolderInputIcon from '@lucide/svelte/icons/folder-input';
	import TrashIcon from '@lucide/svelte/icons/trash';
	import * as m from '#lib/paraglide/messages.js';
	import type { ShareOpsState } from '#lib/share-ops-state.svelte.ts';
	import {
		shareSelectionActions,
		type ShareSelectionAction,
		type ShareTarget
	} from '#lib/share-ops.ts';
	import { Button } from '#lib/components/ui/button/index.ts';

	let {
		ops,
		targets,
		stacked = false
	}: {
		ops: ShareOpsState;
		targets: ShareTarget[];
		/** 画面の下の帯に、アイコンの下に文字を置いて等分に並べる (狭い幅)。 */
		stacked?: boolean;
	} = $props();

	let actions = $derived(shareSelectionActions(ops.dir().access, ops.copyDestinationExists));

	const LOOKS = {
		move: { icon: FolderInputIcon, label: m.shares_move_menu },
		copy: { icon: CopyIcon, label: m.shares_copy_menu },
		download: { icon: DownloadIcon, label: m.action_download },
		delete: { icon: TrashIcon, label: m.action_delete }
	};

	function run(action: ShareSelectionAction) {
		if (action === 'download') void ops.download(targets);
		else if (action === 'delete') ops.open({ kind: 'delete', targets });
		else ops.open({ kind: 'transfer', op: action, targets });
	}
</script>

{#each actions as action (action)}
	{const look = $derived(LOOKS[action])}
	<Button
		variant="ghost"
		size={stacked ? 'default' : 'lg'}
		class={[
			stacked && 'h-14 min-w-0 flex-1 flex-col gap-1 rounded-none px-1 text-xs',
			action === 'delete' && 'text-destructive hover:text-destructive'
		]}
		disabled={targets.length === 0}
		onclick={() => run(action)}
	>
		<look.icon class={stacked ? 'size-5' : undefined} />{look.label()}
	</Button>
{/each}
