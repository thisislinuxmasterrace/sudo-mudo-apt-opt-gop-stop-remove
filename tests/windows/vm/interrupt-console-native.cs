using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;

public static partial class InterruptConsole
{
    private static IntPtr FindTarget(uint wrapperId, long wrapperStart, string expectedPath, out uint targetId,
        out bool canTerminate)
    {
        targetId = 0;
        canTerminate = false;
        List<uint> candidates = new List<uint>();
        string fileName = Path.GetFileName(expectedPath);
        long snapshotStart = DateTime.UtcNow.ToFileTimeUtc();
        Dictionary<uint, uint> parents = SnapshotParents(fileName, candidates);
        foreach (uint pid in candidates)
        {
            IntPtr process = OpenProcess(ObserveProcess | TerminateRight, false, pid);
            bool terminable = process != IntPtr.Zero;
            if (!terminable)
                process = OpenProcess(ObserveProcess, false, pid);
            if (process == IntPtr.Zero)
                continue;
            try
            {
                long started = CreationTime(process);
                if (started > snapshotStart || !DescendsFrom(parents[pid], started, wrapperId, wrapperStart, parents))
                    continue;
                StringBuilder image = new StringBuilder(32768);
                uint length = (uint)image.Capacity;
                if (!QueryFullProcessImageNameW(process, 0, image, ref length) ||
                    !String.Equals(image.ToString(), expectedPath, StringComparison.OrdinalIgnoreCase))
                    continue;
                targetId = pid;
                canTerminate = terminable;
                IntPtr retained = process;
                process = IntPtr.Zero;
                return retained;
            }
            finally
            {
                Release(ref process);
            }
        }
        return IntPtr.Zero;
    }

    private static Dictionary<uint, uint> SnapshotParents(string fileName, List<uint> candidates)
    {
        Dictionary<uint, uint> parents = new Dictionary<uint, uint>();
        IntPtr snapshot = CreateToolhelp32Snapshot(2, 0);
        if (snapshot == new IntPtr(-1))
            throw Error("snapshot processes to find mudo");
        try
        {
            ProcessEntry entry = new ProcessEntry { Size = (uint)Marshal.SizeOf(typeof(ProcessEntry)) };
            Check(Process32FirstW(snapshot, ref entry), "read first process from snapshot");
            do
            {
                parents[entry.Id] = entry.Parent;
                if (candidates != null && String.Equals(entry.Image, fileName, StringComparison.OrdinalIgnoreCase))
                    candidates.Add(entry.Id);
            } while (Process32NextW(snapshot, ref entry));
            if (Marshal.GetLastWin32Error() != 18)
                throw Error("enumerate processes from snapshot");
        }
        finally
        {
            CloseHandle(snapshot);
        }

        return parents;
    }

    private static bool DescendsFrom(uint parent, long childStart, uint wrapperId, long wrapperStart,
        Dictionary<uint, uint> parents)
    {
        for (int depth = 0; depth < 32 && parent != 0 && childStart >= wrapperStart; depth++)
        {
            if (parent == wrapperId)
                return true;
            IntPtr ancestor = OpenProcess(ObserveProcess, false, parent);
            if (ancestor == IntPtr.Zero)
                return false;
            long ancestorStart;
            try { ancestorStart = CreationTime(ancestor); }
            finally { CloseHandle(ancestor); }
            if (ancestorStart > childStart || !parents.TryGetValue(parent, out parent))
                return false;
            childStart = ancestorStart;
        }
        return false;
    }

    private sealed class OutputReader
    {
        private const int Limit = 256 * 1024;
        private static readonly Regex PassStart = new Regex(@"pass 1/[0-9]{1,10}: ", RegexOptions.CultureInvariant);
        private readonly MemoryStream retained = new MemoryStream();
        private readonly Thread thread;
        private volatile Exception failure;
        private volatile bool stop;
        private volatile bool ready;
        private bool truncated;

        internal OutputReader(IntPtr pipe)
        {
            thread = new Thread(new ThreadStart(delegate { Drain(pipe); }));
            thread.IsBackground = true;
            thread.Start();
        }

        internal bool Ready { get { return ready; } }
        internal bool Join(int ms) { return thread.Join(ms); }

        internal void Stop()
        {
            stop = true;
            thread.Join(CleanupMs);
        }

        internal void CheckError()
        {
            if (failure != null)
                throw new IOException("could not drain pseudoconsole output", failure);
        }

        internal string Text()
        {
            lock (retained)
                return Encoding.UTF8.GetString(retained.ToArray()) + (truncated ? "\n[output truncated]" : "");
        }

        private void Drain(IntPtr pipe)
        {
            byte[] buffer = new byte[4096];
            string suffix = "";
            try
            {
                while (!stop)
                {
                    uint available;
                    if (!PeekNamedPipe(pipe, IntPtr.Zero, 0, IntPtr.Zero, out available, IntPtr.Zero))
                    {
                        if (Marshal.GetLastWin32Error() == BrokenPipe)
                            return;
                        throw Error("peek pseudoconsole output pipe");
                    }
                    if (available == 0)
                    {
                        Thread.Sleep(5);
                        continue;
                    }
                    uint count;
                    if (!ReadFile(pipe, buffer, Math.Min(available, (uint)buffer.Length), out count, IntPtr.Zero))
                    {
                        if (Marshal.GetLastWin32Error() == BrokenPipe)
                            return;
                        throw Error("read pseudoconsole output pipe");
                    }
                    if (!ready)
                    {
                        string chunk = suffix + Encoding.ASCII.GetString(buffer, 0, (int)count);
                        // conpty can encode the leading indentation as cursor movement.
                        ready = PassStart.IsMatch(chunk);
                        suffix = chunk.Substring(Math.Max(0, chunk.Length - 32));
                    }
                    lock (retained)
                    {
                        int keep = Math.Min((int)count, Limit - (int)retained.Length);
                        retained.Write(buffer, 0, keep);
                        truncated |= keep < count;
                    }
                }
            }
            catch (Exception ex) { failure = ex; }
            finally { CloseHandle(pipe); }
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Coord
    {
        internal short Width, Height;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfo
    {
        internal int Size;
        internal IntPtr Reserved, Desktop, Title;
        internal uint X, Y, XSize, YSize, XCount, YCount, Fill, Flags;
        internal ushort ShowWindow, ReservedSize;
        internal IntPtr ReservedData, Input, Output, Error;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfoEx
    {
        internal StartupInfo Info;
        internal IntPtr Attributes;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInfo
    {
        internal IntPtr Process, Thread;
        internal uint Id, ThreadId;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct ProcessEntry
    {
        internal uint Size, Usage, Id;
        internal UIntPtr Heap;
        internal uint Module, Threads, Parent;
        internal int Priority;
        internal uint Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
        internal string Image;
    }

    private delegate bool ControlHandler(uint type);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CreatePipe(out IntPtr read, out IntPtr write, IntPtr attributes, uint size);
    [DllImport("kernel32.dll")]
    private static extern int CreatePseudoConsole(Coord size, IntPtr input, IntPtr output, uint flags, out IntPtr console);
    [DllImport("kernel32.dll")]
    private static extern void ClosePseudoConsole(IntPtr console);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, uint flags, ref IntPtr size);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr attribute, IntPtr value,
        IntPtr size, IntPtr previous, IntPtr returnSize);
    [DllImport("kernel32.dll")]
    private static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool CreateProcessW(string application, StringBuilder command, IntPtr processAttributes,
        IntPtr threadAttributes, bool inherit, uint flags, IntPtr environment, string directory,
        ref StartupInfoEx startup, out ProcessInfo process);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool PeekNamedPipe(IntPtr pipe, IntPtr buffer, uint size, IntPtr read,
        out uint available, IntPtr left);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ReadFile(IntPtr file, [Out] byte[] buffer, uint size, out uint read, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool WriteFile(IntPtr file, byte[] buffer, uint size, out uint written, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr handle, uint ms);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool TerminateProcess(IntPtr process, uint exitCode);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetExitCodeProcess(IntPtr process, out uint status);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetProcessTimes(IntPtr process, out long created, out long exited, out long kernel, out long user);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool Process32FirstW(IntPtr snapshot, ref ProcessEntry entry);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool Process32NextW(IntPtr snapshot, ref ProcessEntry entry);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern bool QueryFullProcessImageNameW(IntPtr process, uint flags, StringBuilder path, ref uint length);
    [DllImport("kernel32.dll")]
    private static extern uint GetCurrentProcessId();
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint GetConsoleProcessList([Out] uint[] clients, uint size);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool FreeConsole();
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AttachConsole(uint pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetConsoleCtrlHandler(ControlHandler handler, bool add);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GenerateConsoleCtrlEvent(uint type, uint group);
    [DllImport("kernel32.dll")]
    private static extern IntPtr GetStdHandle(uint kind);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetConsoleMode(IntPtr handle, out uint mode);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetStdHandle(uint kind, IntPtr handle);
}
