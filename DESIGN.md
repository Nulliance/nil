# Null Agent design rules

Consistency across everything comes first. When a new component wants to look
different, change the shared part or the token, not just that component.

## Light

The outlook comes from The Orville: hopeful, humane, calmly competent. Take the
attitude, not the show's artwork or screens.

Light is built into surfaces: a lit top edge, a strip along the lower edge of a
control that brightens to acknowledge you, and a highlight that follows the
pointer. Corners are continuous curves. Color only carries meaning.

| Color       | Means                                 |
| ----------- | ------------------------------------- |
| key         | action and focus                      |
| bounce      | the agent or a bot is working         |
| fault       | something needs fixing                |
| a bot's own | who it is, and what you say to it     |

The logo is the name, "Null Agent", in script (Damion, the face of the Nullbots
wordmark), with no sign beside it. It keeps that face in every skin, and pressing
it goes to the dashboard. A narrow window keeps the N.

Buttons stand up from the hull and are lit from above. Fields are cut into it,
so their light is reversed: shade under the top edge, a lit lip below.

Never use a color as decoration. No outer glows, and nothing moves when pressed.
Every part is designed in both dark and light mode.

## Skins

A skin sets color, shape and type. It is chosen in Settings under Appearance,
apart from light and dark, and every skin comes in both. Both choices are kept
for next time.

- Default is the look these rules describe.
- Nulliance follows nulliance.com: warm near-black paper under a field of stars
  (plain pale grey by day), off-white ink, a quiet blue as key, plain round
  corners, pill-shaped places, Instrument Sans, no strips of light on controls, a
  plain pointer light, a primary button struck in ink, and a short rule before
  each section name.
- A skin is tokens and nothing else (`tokens.css`, then `tokens-nulliance.css`
  over it). Layout, parts, words and motion are shared. Where skins need to
  differ, add a token; no other stylesheet asks which skin is on.
- A skin's light block repeats every color its dark one sets.

## Motion

The interface is fluid, from whole lines down to a single emoji.

- Things come from somewhere and go somewhere: nothing appears or vanishes
  while its neighbours jump.
- Layout is never animated. It lands where it belongs at once, and what is seen
  is carried there from where it was (`components/glide.rs`). Do not animate
  height or margins: items in a flex column will not shrink below their content,
  so they snap.
- Nothing with a border is scaled or cut by a clip shape. Where a bubble or card
  truly changes size, it is the bordered element itself that does.
- What is going leaves the layout at once and fades where it stood, so the rest
  moves once.
- Motion is quick (`--glide`, `--leave`), never overshoots, can be interrupted,
  and never holds anyone up. Opening a view moves nothing.
- With reduced motion asked for, everything is simply in its new place.

So far this covers bot and group conversations.

## Surfaces

Every surface is exactly one of these.

| Surface | Fill            | Edge                       | Used for                          |
| ------- | --------------- | -------------------------- | --------------------------------- |
| panel   | `--fill-panel`  | `--edge-panel` + rim       | the main plate, panels            |
| raised  | `--fill-raised` | `--edge-cap` + rim         | buttons, chips, what you said     |
| bay     | `--fill-field`  | `--edge-field` + rim       | fields, composer, activity        |
| well    | `--fill-well`   | `--edge-well`              | unavailable                       |
| key cap | `--fill-key`    | `--edge-cap` + `--rim-key` | the one primary action            |

## Shape and space

- Spacing comes from the 4px scale (`--space-*`).
- Nested corners are concentric: inner radius = outer radius - gap.
- Controls are `--control-md`, or `--control-sm` where space is tight.
- Dividers are engraved seams (`--fill-seam`).

## Layout

A sidebar on the left holds Find and Dashboard, then your newest chats
under Chats, and every bot and group under Bots. What each is doing is told in the column
of icons: a chat has its lamp there, a bot wears it on its mark. Long names fade
out. Schedules, Skills, Memory and Settings are held to its foot.
A narrow window drops the names, and with them the chats; bots keep their marks.
The rest is one main plate.

- The dashboard is a view of everything: where you start a chat, whatever needs
  you or is working (chats and bots alike), recent chats, the bots, what is
  coming up, and this machine. A group with nothing in it is not shown.
- A chat is its conversation beside its work: plan, changes, output and files.
  The work side appears once there is work. Where there is room for one side
  only, a choice switches between them.
- A bot is its conversation. Details opens beside it: profile, avatar, plan,
  memory, schedules, permissions, model and skills. Where there is no room it takes the
  conversation's place.
- Ctrl+K (Cmd+K) opens the finder over chats, bots and pages.

Layouts follow the width of the plate they sit in, not the width of the window.

Every tab opens with the same heading: its title and one line of summary, at the
top of the page. Only an open conversation has a bar across the top.

Loose text, such as a page heading or the name over a group, sits flush with the
edges of the cards under it. Nothing outside a surface gets an inset of its own.

Every page is set to one width (`--width-page`) and every conversation to one
reading width (`--width-read`), so that edges stay put from tab to tab. A page
does not choose its own.

## Chats and bots

They are separate things.

- A chat is an ordinary session of work with the agent. There can be any number.
  Chats share one model and one set of permissions, set in Settings.
- A bot is a teammate with a name and a job, like a person. It has exactly one
  conversation, which never ends, and its own memory, schedules, model,
  permissions and skills. It can start things itself. One bot may be primary.

## Messaging

It should feel like a full instant messenger.

- Bubbles on both sides: yours to the right, a bot's to the left. The last of a
  run draws one corner in.
- A right click on a message, or Enter on it, opens its menu: quick reactions and
  any emoji, Reply, Copy, Edit on what you said, and Delete. Chats have the same
  menu without reactions or Edit.
- Reactions are emoji, pinned over the top corner of the bubble. There can be any
  number. Matching ones are counted together, yours are rimmed in key, and
  pressing one adds or takes back yours. Bots react too.
- A reply carries a quote, which leads back to what it quotes. What you are
  replying to or editing sits above the box until sent or dismissed.
- The one-line composer keeps emoji to hand.
- Your newest message says Delivered, then Read. Typing dots show an answer is
  coming. You can send while it works.
- Times, schedules and handoffs are quiet centred lines.
- What a bot does, changes or asks arrives as a card in the conversation.

## Groups

- A group is one conversation with two to six bots. Each bot's run carries its
  name and mark.
- Type @ to call a bot by name, or @all. With no name, a reply goes to whoever
  you are replying to, else your primary bot if it is there, else the first.
- A group's mark is two of its bots' marks. Details holds its name, who is in it,
  and Delete. Deleting a group keeps its bots.

## Avatars

- A bot's mark is a five by five pixel pattern on dark glass, the same by day and
  night, after the marks in nullbots. A new bot gets one suggested by its name.
- Pattern and color can be picked, shuffled, or the color set to anything.
- Bubbles you send to a bot take its color, with dark or light words as the color
  needs. A message to several bots at once stays in key.
- The pattern moves while the bot works, and its signal turns amber and calls
  while it waits for you. Reduced motion holds it still.

## Memory and continuity

A bot's conversation never ends, so what carries forward has to be visible.

- When a bot keeps something it says so with a quiet line. Pressing the line
  opens what was kept, to correct or forget. The same controls sit in the bot's
  details and on the Memory page.
- You can also just ask: to remember something, what it remembers, or to forget
  it.
- Once forgotten, the line says only that. The words are not repeated.
- The work log lists what a bot has done, by day.
- The first thing to happen each day starts with a time.

## Asking and deleting

- A request is answered in one place. In a chat that is beside the work, and the
  conversation only points there. In a bot's conversation it is the card itself.
- The answers are always Not now, Always allow and Allow once.
- A request that only runs a command can be answered from its card on the
  dashboard. One that edits files is reviewed first, where the change can be seen.
- Deleting a bot or a schedule takes two presses.

## Parts

Build from these before writing new markup: `Button`, `TextField`, `Panel`
(which can open something), `Row` (with a mark, or as a place in the sidebar),
`Avatar`, `Faces` and `LookEditor`, `Switch`, `Chip`, `Kbd`, `Status` and
`Lamp`, `Plan`, `Menu` and `MenuItem`, `EmojiPicker`, `Composer` (full, or one
line for messaging), the chat parts (`Said`, `Reply`, `Steps`, `Change`), the
messaging parts (`Bubble`, `Quote`, `Typing`, `Note`) and `Icon`.

Each has a Rust file in `ui/src/components` and its looks in `ui/styles`. New
parts take their rim and pointer highlight from the `rimmed` and `spotted`
classes in `base.css`. `app.css` and `bench.css` hold layout. Pieces that only
arrange parts for several screens live in `ui/src/app/cards.rs`.

## Words

Sentence case, plain verbs. A thing keeps one name everywhere: a "chat" is a
session of work, a "bot" is a teammate you message, a "group" is several of them
in one conversation, work a bot starts on its own
is a "schedule", the agent or a bot is "working", and you "stop" it.

## Enforcement

`cargo test -p null-ui` fails if any stylesheet other than the token files writes
its own color, type, radius or timing. Spacing and surface choice are not
checked automatically.
