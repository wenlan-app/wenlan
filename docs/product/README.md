# Product requirements

One page per big feature, between the promises and stories in
[Wenlan on one page](../ux/spec.md#wenlan-on-one-page) and the detailed spec requirements
below them. A story says what a person does. A requirement says exactly what
must be true for it to count as done.

In the order of "What matters now":

- [Pages you can trust](trusted-pages.md)
- [One set of rules and skills](rules-and-skills.md)
- [It remembers, and finds it again](memory.md)
- [Stays right by itself](stays-right.md)
- [The first day](first-day.md)
- [Sign in to sync](sign-in.md)

Each page has the same five parts: the story it serves, what must be true,
about ten examples with their expected results, what falls short today, and
what is left out. Write the examples before the code. Keep the page to one
screen or two and link to the spec requirements instead of repeating them.

The last column of the examples names what checks each one: a line of the
nightly product check, a test, or "Not checked". `scripts/product_check.test.py`
fails when a name there does not exist.
