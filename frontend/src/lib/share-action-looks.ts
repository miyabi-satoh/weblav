import CopyIcon from '@lucide/svelte/icons/copy';
import DownloadIcon from '@lucide/svelte/icons/download';
import FolderInputIcon from '@lucide/svelte/icons/folder-input';
import HouseIcon from '@lucide/svelte/icons/house';
import TextCursorInputIcon from '@lucide/svelte/icons/text-cursor-input';
import TrashIcon from '@lucide/svelte/icons/trash';
import type { Component } from 'svelte';
import * as m from '#lib/paraglide/messages.js';
import type { ShareAction } from '#lib/share-ops.ts';

/** 共有の中の操作の、アイコンと名前。行の ⋮ と、選んだいくつかへの操作のボタンで揃える。 */
export const SHARE_ACTION_LOOKS: Record<
	ShareAction,
	{ icon: Component<{ class?: string }>; label: () => string }
> = {
	rename: { icon: TextCursorInputIcon, label: m.shares_rename_menu },
	move: { icon: FolderInputIcon, label: m.shares_move_menu },
	copy: { icon: CopyIcon, label: m.shares_copy_menu },
	download: { icon: DownloadIcon, label: m.action_download },
	listOnHome: { icon: HouseIcon, label: m.shares_list_on_home_menu },
	delete: { icon: TrashIcon, label: m.action_delete }
};
