/** Look of menus, dialogs and tooltips (SPEC §11): `plain` = opaque, the others are glass. */
export type PopStyle = 'plain' | 'frosted' | 'liquid' | 'smoke';
export const POP_STYLES: [PopStyle, string][] = [['plain', 'opachi'], ['frosted', 'Frosted'], ['liquid', 'Liquid'], ['smoke', 'Smoke']];
