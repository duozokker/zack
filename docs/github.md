# GitHub

Branches and pull requests move their issues. An issue shows its pull request, the checks and the review.

## Connect

1. An admin opens `/github` on your server and presses **Connect GitHub**. GitHub creates a private app for your team, so nobody copies a key. The server needs an `https` address.
2. Choose the repositories on GitHub.
3. Choose the project whose issues each repository may move.

A project with an issue prefix can use `mar-1-printer` or `MAR-1` in the examples below. Earlier keys still work, but only the repository connected to the issue's current project can move it.

## What happens then

| On GitHub | In Zack |
| --- | --- |
| A new branch like `z-12-printer` | Z-12 is in progress |
| A pull request with `Z-12` in its branch or title | It is linked to Z-12 and shows its checks and review there |
| It is merged into the default branch | Z-12 is done, or in review if the issue needs a review |
| `part of Z-12` or `ref Z-12` in the title | Only the link |
| Closed without merging | Z-12 goes back to Todo |

Private issues, forks and people from outside move nothing. A status that somebody set by hand afterwards stays. Every change stands in the history of the issue and can be undone.

You can import the open issues of a repository once. Everyone in Zack can read them.

## What Zack may do there

It reads issues, pull requests and checks. GitHub also requires read access to code before it reports new branches. Zack fetches no files.

Comments stay where they are. If you allow comment sharing when you connect, an admin can turn it on for each repository. New comments of members then appear in Zack, and the author of a comment in Zack can send it to GitHub, one at a time.

## Stop

**Disconnect** on `/github` deletes the keys at once. Issues and their history stay. Delete the app on GitHub too.
