// Every window that a person could see, as soon as it is there, and for how long.
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public class Seen {
  delegate bool Each(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  class One { public string Name; public DateTime First, Last; }
  readonly Dictionary<IntPtr, One> all = new Dictionary<IntPtr, One>();
  readonly HashSet<IntPtr> old = new HashSet<IntPtr>();
  // `onlyNew`: what is there already does not count.
  public Seen(bool onlyNew) { if (onlyNew) Look(delegate(IntPtr w) { old.Add(w); }); }
  static void Look(Action<IntPtr> on) {
    EnumWindows(delegate(IntPtr w, IntPtr p) { if (IsWindowVisible(w)) on(w); return true; }, IntPtr.Zero);
  }
  public string[] For(int ms) {
    DateTime end = DateTime.Now.AddMilliseconds(ms);
    while (DateTime.Now < end) {
      Look(delegate(IntPtr w) {
        if (old.Contains(w)) return;
        StringBuilder c = new StringBuilder(200), t = new StringBuilder(200);
        GetClassName(w, c, 200); GetWindowText(w, t, 200);
        One one;
        if (!all.TryGetValue(w, out one)) { one = new One(); one.First = DateTime.Now; all[w] = one; }
        one.Name = c + " | " + t; one.Last = DateTime.Now;
      });
      System.Threading.Thread.Sleep(5);
    }
    return Longer(-1);
  }
  public string[] Longer(int ms) {
    List<string> names = new List<string>();
    foreach (One one in all.Values) {
      double time = (one.Last - one.First).TotalMilliseconds;
      if (time > ms) names.Add(one.Name + " (" + (int)time + " ms)");
    }
    return names.ToArray();
  }
}
