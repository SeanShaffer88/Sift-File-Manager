# Design review — navigation and colour

Dana walked through the new tab strip and the folder colour picker.

## Feedback
The colour inheritance rule needs to be visible. Users set a colour on a project
folder and then navigate six levels down; if the tint disappears they assume the
feature is broken. Keep a subtle tint on the breadcrumb and the row background so
the inherited context is always legible.

Tag nesting: "Project/Client A/Urgent" must be a single first-class tag, not
three labels stacked. Filtering on the parent should include all descendants.

## Open questions
Should a locked tab ignore navigation or warn? Decision: it warns once per
session, then silently holds.
