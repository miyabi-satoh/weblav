<script lang="ts">
	/** 閲覧の画面から追加するコンテンツの種別の項目。ホームの「追加」とグループの見出しの⋮で共有する。 */
	import { contentTypeIcon } from '#lib/content-types.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { components } from '#lib/api/schema.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';

	let { onSelect }: { onSelect: (type: components['schemas']['ContentType']) => void } = $props();

	// 種類を選んで追加するので、`onSelect` に渡す種類の、一覧の行と同じ絵柄にする。
	const LinkIcon = contentTypeIcon('link');
	const FolderIcon = contentTypeIcon('folder');
	const GroupIcon = contentTypeIcon('group');
</script>

<DropdownMenu.Item onSelect={() => onSelect('link')}>
	<LinkIcon />{m.contents_add_link_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('folder')}>
	<FolderIcon />{m.contents_add_shortcut_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('group')}>
	<GroupIcon />{m.contents_add_group_menu()}
</DropdownMenu.Item>
