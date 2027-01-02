# How Kept looks

The clip is the most colourful thing on screen. Everything around it is dark, flat and quiet, and purple is only used for what you can act on or what you are keeping.

## Colours

They live in `Look`, in `crates/kept-library/ui/parts.slint`. Use the name, not the number.

| Name | Value | For |
|---|---|---|
| `back` | `#0d0d10` | Behind the clips and the settings |
| `panel` | `#18181c` | Top bar, sidebar, the open clip |
| `card` | `#1b1b20` | Cards, menus, groups of settings |
| `raised`, `raised-more` | `#2a2a31`, `#373740` | Buttons, and the same with the mouse over them |
| `lane` | `#111114` | Behind sound and film strips |
| `text`, `quiet` | `#f3f3f6`, `#a5a5b0` | What you read, and what you may skip |
| `accent` | `#9182ff` | The main button, what is chosen, the part of a clip you keep |
| `star` | `#ffcf5c` | Favorites |
| `good`, `danger` | `#6ddfa9`, `#ff8c8c` | It worked, and it deletes something |

In the storage panel, clips are `accent`, long recordings `mint`, pictures `star` and saved files `blue`. A colour always has its name written beside it.

## Type and space

Kept Sans, our own letters, in `fonts`. Where a name has letters that it lacks, Windows' own are used. 14 px for almost everything, 20 px bold for the name of a page, 16 px bold for a day, 13 px for explanations and 11 px only under the sidebar icons.

Space comes in steps of 4. Cards are 16 apart and pages have 24 at the sides. Corners are 8 on cards and menus, 6 on buttons.

## Pieces

- **Main button.** One on a screen, purple with dark text. Everything else is `raised`, or has no background until the mouse is over it.
- **Icons.** Solid, one colour. An icon without a word needs a label for screen readers. Apps and games use their own icon, and services their own logo.
- **Key cap.** Every key is drawn as a key, with what it does written beside it.
- **Timeline.** One purple frame around the picture and every sound. What is outside it is darkened, never hidden.
- **The ghost.** It appears when something has happened or there is nothing to show, with a face that fits. It is never decoration beside something you are working on.

## Three things it never does

1. Show an icon as the only explanation of something new.
2. Move a button while you are about to press it.
3. Use blur, shadows or movement that costs the game anything. The windows are drawn by the processor, and only when something changes.
