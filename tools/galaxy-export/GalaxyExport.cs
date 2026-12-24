// SkipperGalaxyExport: reads a whole AVEVA System Platform galaxy through GRAccess and writes
// what the Skipper AVEVA import needs, in one go:
//
//   galaxy-dump.csv   every instance (or those of one area), the same file as
//                     Galaxy > Export > Galaxy Dump in the IDE;
//   templates.json    every template with its parent, toolset, number of instances and
//                     scripts, read from the template itself, so locked scripts have their code;
//   export-log.txt    what was read, and objects that were checked out at the time.
//
// READ ONLY. The tool logs in, queries and exports. It never checks out, saves, checks in,
// deploys, undeploys or changes anything in the galaxy. A test in the Skipper repository
// (crates/skipper-aveva/src/templates.rs) fails if a call that changes the galaxy appears
// in this file.
//
// GRAccess is a 32-bit COM component: build for x86 and keep Main [STAThread]. Failed calls
// do not throw; check CommandResult after each call. Collections are 1-based.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Text;
using ArchestrA.GRAccess;

namespace Skipper.GalaxyExport
{
    static class Program
    {
        const string Usage =
            "Usage:\r\n" +
            "  SkipperGalaxyExport.exe -List [-Node <GR node>]\r\n" +
            "  SkipperGalaxyExport.exe -Galaxy <name> [-Node <GR node>] [-User <user>]\r\n" +
            "                          [-Area <area>] [-Out <folder>] [-NoDump]\r\n" +
            "\r\n" +
            "  -List    list the galaxies on the node\r\n" +
            "  -Galaxy  galaxy to read\r\n" +
            "  -Node    Galaxy Repository node (default: this computer)\r\n" +
            "  -User    galaxy user when security is on; the password is asked\r\n" +
            "  -Area    only the instances in this area and its sub-areas (templates: all)\r\n" +
            "  -Out     output folder (default: .\\skipper-export-<galaxy>-<date>)\r\n" +
            "  -NoDump  only templates.json, no Galaxy dump\r\n" +
            "\r\n" +
            "Read only: nothing in the galaxy is checked out, changed or deployed.";

        [STAThread]
        static int Main(string[] args)
        {
            Dictionary<string, string> opt;
            try
            {
                opt = ParseArgs(args);
            }
            catch (ArgumentException ex)
            {
                Console.Error.WriteLine(ex.Message);
                Console.Error.WriteLine(Usage);
                return 2;
            }
            if (opt.ContainsKey("help") || (!opt.ContainsKey("list") && !opt.ContainsKey("galaxy")))
            {
                Console.WriteLine(Usage);
                return opt.ContainsKey("help") ? 0 : 2;
            }

            string node = Get(opt, "node", Environment.MachineName);
            GRAccessApp app = new GRAccessApp();
            try
            {
                IGalaxies galaxies = app.QueryGalaxies(node);
                Check(app.CommandResult, "QueryGalaxies on " + node);
                if (opt.ContainsKey("list"))
                {
                    foreach (IGalaxy g in galaxies)
                        Console.WriteLine(g.Name);
                    return 0;
                }

                string wanted = opt["galaxy"];
                IGalaxy galaxy = null;
                List<string> names = new List<string>();
                foreach (IGalaxy g in galaxies)
                {
                    names.Add(g.Name);
                    if (string.Equals(g.Name, wanted, StringComparison.OrdinalIgnoreCase))
                        galaxy = g;
                }
                if (galaxy == null)
                    throw new ExportException("Galaxy '" + wanted + "' not found on " + node
                        + ". Galaxies there: " + string.Join(", ", names.ToArray()));

                string user = Get(opt, "user", "");
                string password = user.Length > 0 ? AskPassword(user) : "";
                galaxy.Login(user, password);
                Check(galaxy.CommandResult, "Login to " + galaxy.Name);
                try
                {
                    return Export(galaxy, opt);
                }
                finally
                {
                    galaxy.Logout();
                }
            }
            catch (ExportException ex)
            {
                Console.Error.WriteLine("Error: " + ex.Message);
                return 1;
            }
            finally
            {
                GC.KeepAlive(app);
            }
        }

        static int Export(IGalaxy galaxy, Dictionary<string, string> opt)
        {
            Stopwatch clock = Stopwatch.StartNew();
            string outDir = Get(opt, "out",
                Path.Combine(Environment.CurrentDirectory,
                    "skipper-export-" + galaxy.Name + "-" + DateTime.Now.ToString("yyyyMMdd-HHmmss")));
            Directory.CreateDirectory(outDir);
            Log log = new Log(Path.Combine(outDir, "export-log.txt"));
            log.Line("Galaxy " + galaxy.Name + ", read " + DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss")
                + " by SkipperGalaxyExport (read only)");

            // Instances: all, or one area tree.
            List<IgObject> instances = opt.ContainsKey("area")
                ? InstancesInArea(galaxy, opt["area"])
                : Query(galaxy, EgObjectIsTemplateOrInstance.gObjectIsInstance);
            log.Line(instances.Count + " instance(s)" + (opt.ContainsKey("area") ? " in area " + opt["area"] : ""));

            Dictionary<string, int> perTemplate = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
            List<string> checkedOut = new List<string>();
            foreach (IgObject o in instances)
            {
                string t = o.DerivedFrom ?? "";
                int n;
                perTemplate.TryGetValue(t, out n);
                perTemplate[t] = n + 1;
                if (o.CheckoutStatus != ECheckoutStatus.notCheckedOut)
                    checkedOut.Add(o.Tagname);
            }

            if (!opt.ContainsKey("nodump") && instances.Count > 0)
            {
                string dump = Path.Combine(outDir, "galaxy-dump.csv");
                IgObjects selection = galaxy.CreategObjectCollection();
                Check(galaxy.CommandResult, "Create an object collection");
                foreach (IgObject o in instances)
                    selection.Add(o);
                log.Line("Writing the Galaxy dump " + dump + " ...");
                selection.ExportObjects(EExportType.exportAsCSV, dump);
                CheckAll(selection.CommandResults, "Galaxy dump");
                if (!File.Exists(dump))
                    throw new ExportException("The Galaxy dump reported success, but " + dump + " was not written.");
                log.Line("Galaxy dump: " + new FileInfo(dump).Length.ToString("N0") + " bytes");
            }

            // Templates with their scripts, read from the template itself.
            List<IgObject> templates = Query(galaxy, EgObjectIsTemplateOrInstance.gObjectIsTemplate);
            log.Line(templates.Count + " template(s)");
            string json = Path.Combine(outDir, "templates.json");
            int scripts = 0, withCode = 0, done = 0;
            using (StreamWriter w = new StreamWriter(json, false, new UTF8Encoding(false)))
            {
                w.WriteLine("{");
                w.WriteLine("  \"format\": \"skipper-galaxy-templates\",");
                w.WriteLine("  \"version\": 1,");
                w.WriteLine("  \"galaxy\": " + Json(galaxy.Name) + ",");
                w.WriteLine("  \"templates\": [");
                bool firstTemplate = true;
                foreach (IgObject t in templates)
                {
                    if (t.CheckoutStatus != ECheckoutStatus.notCheckedOut)
                        checkedOut.Add(t.Tagname);
                    Dictionary<string, string> values = ReadAttributes(t);
                    List<string> scriptNames = ScriptNames(values);
                    int count;
                    perTemplate.TryGetValue(t.Tagname, out count);

                    w.WriteLine((firstTemplate ? "" : ",") + "    {");
                    firstTemplate = false;
                    w.WriteLine("      \"name\": " + Json(t.Tagname) + ",");
                    w.WriteLine("      \"derived_from\": " + Json(t.DerivedFrom ?? "") + ",");
                    w.WriteLine("      \"toolset\": " + Json(Toolset(t)) + ",");
                    w.WriteLine("      \"instances\": " + count + ",");
                    w.WriteLine("      \"scripts\": [");
                    for (int i = 0; i < scriptNames.Count; i++)
                    {
                        string s = scriptNames[i];
                        string execute = Value(values, s + ".ExecuteText");
                        scripts++;
                        if (execute.Length > 0)
                            withCode++;
                        w.Write("        { \"name\": " + Json(s));
                        w.Write(", \"trigger_type\": " + Json(Value(values, s + ".TriggerType")));
                        w.Write(", \"expression\": " + Json(Value(values, s + ".Expression")));
                        w.Write(", \"declarations\": " + Json(Value(values, s + ".DeclarationsText")));
                        w.Write(", \"execute\": " + Json(execute));
                        w.Write(", \"startup\": " + Json(Value(values, s + ".StartupText")));
                        w.Write(", \"shutdown\": " + Json(Value(values, s + ".ShutdownText")));
                        w.Write(", \"on_scan\": " + Json(Value(values, s + ".OnScanText")));
                        w.Write(", \"off_scan\": " + Json(Value(values, s + ".OffScanText")));
                        w.WriteLine(" }" + (i + 1 < scriptNames.Count ? "," : ""));
                    }
                    w.WriteLine("      ]");
                    w.Write("    }");

                    // GRAccessApp.exe builds every attribute collection in its own process; let
                    // .NET release them now and then, or a large galaxy runs it out of memory.
                    if (++done % 40 == 0)
                    {
                        GC.Collect();
                        GC.WaitForPendingFinalizers();
                        Console.WriteLine("  " + done + " / " + templates.Count + " templates");
                    }
                }
                w.WriteLine();
                w.WriteLine("  ]");
                w.WriteLine("}");
            }
            log.Line("templates.json: " + templates.Count + " template(s), " + scripts + " script(s), "
                + withCode + " with code in the template that defines or overrides them");
            if (checkedOut.Count > 0)
                log.Line("Checked out while reading (their latest edits are not in the export): "
                    + string.Join(", ", checkedOut.ToArray()));
            log.Line("Done in " + clock.Elapsed.TotalSeconds.ToString("0") + " s. Output: " + outDir);
            log.Line("Next: in Skipper, Engineering > Import > AVEVA Galaxy dump, choose galaxy-dump.csv and templates.json together.");
            log.Close();
            return checkedOut.Count > 0 ? 3 : 0;
        }

        static List<IgObject> Query(IGalaxy galaxy, EgObjectIsTemplateOrInstance kind)
        {
            IgObjects found = galaxy.QueryObjects(kind, EConditionType.namedLike, "%", EMatch.MatchCondition);
            Check(galaxy.CommandResult, "QueryObjects");
            List<IgObject> list = new List<IgObject>();
            foreach (IgObject o in found)
                list.Add(o);
            return list;
        }

        // The area, its sub-areas and every object in them (contained objects included).
        static List<IgObject> InstancesInArea(IGalaxy galaxy, string area)
        {
            string[] names = { area };
            IgObjects top = galaxy.QueryObjectsByName(EgObjectIsTemplateOrInstance.gObjectIsInstance, ref names);
            Check(galaxy.CommandResult, "Find area " + area);
            if (top.count == 0)
                throw new ExportException("Area '" + area + "' not found.");
            IgObject start = top[1];
            if (start.category != ECATEGORY.idxCategoryArea)
                throw new ExportException("'" + area + "' is not an area.");

            List<IgObject> result = new List<IgObject> { start };
            HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { start.Tagname };
            Queue<string> areas = new Queue<string>();
            areas.Enqueue(start.Tagname);
            while (areas.Count > 0)
            {
                string a = areas.Dequeue();
                IgObjects inArea = galaxy.QueryObjects(EgObjectIsTemplateOrInstance.gObjectIsInstance,
                    EConditionType.belongsToArea, a, EMatch.MatchCondition);
                Check(galaxy.CommandResult, "Objects in area " + a);
                foreach (IgObject o in inArea)
                {
                    if (!seen.Add(o.Tagname))
                        continue;
                    result.Add(o);
                    if (o.category == ECATEGORY.idxCategoryArea)
                        areas.Enqueue(o.Tagname);
                }
            }
            return result;
        }

        // Name -> value of every attribute of one object, read once.
        static Dictionary<string, string> ReadAttributes(IgObject o)
        {
            Dictionary<string, string> values = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            IAttributes attributes = o.Attributes;
            Check(o.CommandResult, "Attributes of " + o.Tagname);
            foreach (IAttribute a in attributes)
            {
                string name = a.Name ?? "";
                if (name.Length == 0 || values.ContainsKey(name))
                    continue;
                if (!IsScriptAttribute(name))
                    continue;
                string v;
                try
                {
                    v = a.value == null ? "" : (a.value.GetString() ?? "");
                }
                catch (System.Runtime.InteropServices.COMException)
                {
                    v = "";
                }
                values[name] = v;
            }
            return values;
        }

        static readonly string[] ScriptParts =
        {
            ".ExecuteText", ".TriggerType", ".Expression", ".DeclarationsText",
            ".StartupText", ".ShutdownText", ".OnScanText", ".OffScanText",
        };

        static bool IsScriptAttribute(string name)
        {
            foreach (string p in ScriptParts)
                if (name.EndsWith(p, StringComparison.OrdinalIgnoreCase))
                    return true;
            return false;
        }

        static List<string> ScriptNames(Dictionary<string, string> values)
        {
            List<string> names = new List<string>();
            foreach (string k in values.Keys)
            {
                if (!k.EndsWith(".ExecuteText", StringComparison.OrdinalIgnoreCase))
                    continue;
                string n = k.Substring(0, k.Length - ".ExecuteText".Length);
                if (n.Length > 0 && !n.StartsWith("_", StringComparison.Ordinal) && n.IndexOf('.') < 0)
                    names.Add(n);
            }
            names.Sort(StringComparer.OrdinalIgnoreCase);
            return names;
        }

        static string Value(Dictionary<string, string> values, string name)
        {
            string v;
            if (!values.TryGetValue(name, out v))
                return "";
            return string.Equals(v.Trim(), "No Data", StringComparison.OrdinalIgnoreCase) ? "" : v;
        }

        static string Toolset(IgObject template)
        {
            try
            {
                ITemplate t = template as ITemplate;
                return t == null ? "" : (t.Toolset ?? "");
            }
            catch (System.Runtime.InteropServices.COMException)
            {
                return "";
            }
        }

        static string Json(string s)
        {
            StringBuilder b = new StringBuilder(s.Length + 2);
            b.Append('"');
            foreach (char c in s)
            {
                switch (c)
                {
                    case '"': b.Append("\\\""); break;
                    case '\\': b.Append("\\\\"); break;
                    case '\n': b.Append("\\n"); break;
                    case '\r': b.Append("\\r"); break;
                    case '\t': b.Append("\\t"); break;
                    default:
                        if (c < ' ')
                            b.Append("\\u").Append(((int)c).ToString("x4"));
                        else
                            b.Append(c);
                        break;
                }
            }
            b.Append('"');
            return b.ToString();
        }

        static void Check(ICommandResult result, string step)
        {
            if (result == null)
                throw new ExportException(step + " failed: GRAccess returned no result.");
            if (result.Successful)
                return;
            string detail = (result.Text ?? "").Trim();
            string custom = (result.CustomMessage ?? "").Trim();
            throw new ExportException(step + " failed: " + detail + (custom.Length > 0 ? " - " + custom : ""));
        }

        static void CheckAll(ICommandResults results, string step)
        {
            if (results == null || results.CompletelySuccessful)
                return;
            List<string> problems = new List<string>();
            foreach (ICommandResult r in results)
            {
                if (r.Successful)
                    continue;
                string custom = (r.CustomMessage ?? "").Trim();
                problems.Add((r.Text ?? "").Trim() + (custom.Length > 0 ? " - " + custom : ""));
            }
            throw new ExportException(step + " failed: " + string.Join("; ", problems.ToArray()));
        }

        static string AskPassword(string user)
        {
            Console.Write("Password for " + user + ": ");
            StringBuilder b = new StringBuilder();
            while (true)
            {
                ConsoleKeyInfo k = Console.ReadKey(true);
                if (k.Key == ConsoleKey.Enter)
                    break;
                if (k.Key == ConsoleKey.Backspace)
                {
                    if (b.Length > 0)
                        b.Length--;
                    continue;
                }
                b.Append(k.KeyChar);
            }
            Console.WriteLine();
            return b.ToString();
        }

        static Dictionary<string, string> ParseArgs(string[] args)
        {
            Dictionary<string, string> opt = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            string[] flags = { "list", "nodump", "help" };
            string[] withValue = { "galaxy", "node", "user", "area", "out" };
            for (int i = 0; i < args.Length; i++)
            {
                string a = args[i].TrimStart('-', '/').ToLowerInvariant();
                if (a == "?" || a == "h")
                    a = "help";
                if (Array.IndexOf(flags, a) >= 0)
                    opt[a] = "";
                else if (Array.IndexOf(withValue, a) >= 0)
                {
                    if (i + 1 >= args.Length)
                        throw new ArgumentException("-" + a + " needs a value.");
                    opt[a] = args[++i];
                }
                else
                    throw new ArgumentException("Unknown option " + args[i] + ".");
            }
            return opt;
        }

        static string Get(Dictionary<string, string> opt, string key, string fallback)
        {
            string v;
            return opt.TryGetValue(key, out v) && v.Length > 0 ? v : fallback;
        }
    }

    class ExportException : Exception
    {
        public ExportException(string message) : base(message) { }
    }

    // Writes to the console and to export-log.txt.
    class Log
    {
        readonly StreamWriter file;

        public Log(string path)
        {
            file = new StreamWriter(path, false, new UTF8Encoding(false));
        }

        public void Line(string text)
        {
            Console.WriteLine(text);
            file.WriteLine(text);
            file.Flush();
        }

        public void Close()
        {
            file.Close();
        }
    }
}
