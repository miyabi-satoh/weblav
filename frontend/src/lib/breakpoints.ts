import { MediaQuery } from 'svelte/reactivity';

/** Tailwind の sm (40rem) 以上か。 */
export const smUp = new MediaQuery('min-width: 40rem');

/** Tailwind の md (48rem) 以上か。 */
export const mdUp = new MediaQuery('min-width: 48rem');
