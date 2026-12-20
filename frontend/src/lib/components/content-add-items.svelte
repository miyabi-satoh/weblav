<script lang="ts">
	/** 閲覧の画面から追加するコンテンツの種別の項目。ホームの「追加」とグループの見出しの⋮で共有する。 */
	import { contentTypeIcon } from '#lib/content-types.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { components } from '#lib/api/schema.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';

	let { onSelect }: { onSelect: (type: components['schemas']['ContentType']) => void } = $props();

	// 種類を選んで追加するので、一覧の行と同じ種類の絵柄にする。
	const LinkIcon = contentTypeIcon('link');
	const ShortcutIcon = contentTypeIcon('shortcut');
	const GroupIcon = contentTypeIcon('group');
</script>

<DropdownMenu.Item onSelect={() => onSelect('link')}>
	<LinkIcon />{m.contents_add_link_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('folder')}>
	<ShortcutIcon />{m.contents_add_shortcut_menu()}
</DropdownMenu.Item>
<DropdownMenu.Item onSelect={() => onSelect('group')}>
	<GroupIcon />{m.contents_add_group_menu()}
</DropdownMenu.Item>
