# Sample calls

One call for each tool that has a page in this crate, and what the crate shows for it. The apps test their drawing against these files, so a change of words here shows up in each of them.

Each file is `{"call": …, "shown": …}`: `call` is what an app hands to `occ_call_view`, and `shown` is the answer. A file is named after the tool as its builder knows it; some of the calls carry the name the tool has today (`aft_search.json` is a call of `search`).

`more/` has the cases that are about how a call stands and not about its tool: running, refused, failed, cut short, still being read, with pictures, with the page of the tool's module, and calls that end at their plain fields.

Every name, path, id and digest in here is invented.

To add a sample, write a file with its `call`. This writes every `shown` anew, for the files that are there:

```sh
OCCIPITAL_BLESS_VECTORS=1 cargo test -p cortexkit-occipital-call-view --test samples
```
