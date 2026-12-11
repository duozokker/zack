/** Replace capture-server origins and token prefixes or full tokens in visible text, including after a re-render. */
export async function showDemoValues(
  // biome-ignore lint/suspicious/noExplicitAny: dynamically loaded Playwright Page
  page: any,
  origin: string,
  demoOrigin: string,
) {
  await page.evaluate(
    ({ from, to }: { from: string; to: string }) => {
      const scrub = (s: string) =>
        s
          .replaceAll(from, to)
          .replace(/https?:\/\/localhost:\d+/g, to)
          .replace(/https?:\/\/127\.0\.0\.1:\d+/g, to)
          .replace(/\bzk_[A-Za-z0-9_-]{12,}(?![A-Za-z0-9_-])/g, "DEMO-ONLY");
      const cleanTree = (root: Node) => {
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        let node = walker.nextNode();
        while (node) {
          const val = node.nodeValue;
          if (val) {
            const next = scrub(val);
            if (next !== val) node.nodeValue = next;
          }
          node = walker.nextNode();
        }
      };
      cleanTree(document.body);
      const w = window as unknown as { __zackSanitizer?: MutationObserver };
      w.__zackSanitizer?.disconnect();
      const obs = new MutationObserver(() => cleanTree(document.body));
      obs.observe(document.body, {
        subtree: true,
        childList: true,
        characterData: true,
      });
      w.__zackSanitizer = obs;
    },
    { from: origin, to: demoOrigin },
  );
}
