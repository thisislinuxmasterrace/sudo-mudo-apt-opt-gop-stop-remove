using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public class InterruptResult
{
    public int SudoExit { get; private set; }
    public int? MudoExit { get; private set; }
    public bool Delivered { get; private set; }
    public string Output { get; private set; }

    internal InterruptResult(int sudoExit, int? mudoExit, bool delivered, string output)
    {
        SudoExit = sudoExit;
        MudoExit = mudoExit;
        Delivered = delivered;
        Output = output;
    }
}

public static partial class InterruptConsole
{
    private const int CleanupMs = 2000;
    private const uint ObserveProcess = 0x00101000;
    private const uint TerminateRight = 1;
    private const uint ExtendedStartupInfoPresent = 0x00080000;
    private const uint UseStandardHandles = 0x00000100;
    private const uint Inheritable = 1;
    private const int HandleListAttribute = 0x00020002;
    private const int PseudoconsoleAttribute = 0x00020016;
    private const uint CtrlBreakEvent = 1;
    private const uint WaitTimeout = 258;
    private const int BrokenPipe = 109;
    private static readonly object ConsoleLock = new object();

    public static InterruptResult Run(string sudo, string[] args, string eventName, int delayMs, int timeoutMs)
    {
        if (!AbsolutePath(sudo) || args == null || args.Length == 0 || !AbsolutePath(args[0]))
            throw new ArgumentException("sudo and the first argument must be absolute executable paths");
        if (eventName != "none" && eventName != "ctrl-c" && eventName != "ctrl-break" && eventName != "close")
            throw new ArgumentException("unknown console event: " + eventName, "eventName");
        if (delayMs < 0 || timeoutMs <= 0)
            throw new ArgumentException("the delay must be nonnegative and the timeout must be positive");

        lock (ConsoleLock)
            return RunIsolated(sudo, args, eventName, delayMs, timeoutMs);
    }

    private static InterruptResult RunIsolated(string sudo, string[] args, string eventName, int delayMs, int timeoutMs)
    {
        Stopwatch clock = Stopwatch.StartNew();
        IntPtr input = IntPtr.Zero, conInput = IntPtr.Zero, output = IntPtr.Zero, conOutput = IntPtr.Zero;
        IntPtr console = IntPtr.Zero;
        ProcessInfo wrapper = new ProcessInfo();
        IntPtr target = IntPtr.Zero;
        bool canTerminate = false;
        uint targetId = 0;
        OutputReader reader = null;
        Thread closer = null;
        bool completed = false;

        try
        {
            Check(CreatePipe(out conInput, out input, IntPtr.Zero, 0), "create pseudoconsole input pipe");
            Check(CreatePipe(out output, out conOutput, IntPtr.Zero, 0), "create pseudoconsole output pipe");
            int hr = CreatePseudoConsole(new Coord { Width = 160, Height = 40 }, conInput, conOutput, 0, out console);
            if (hr != 0)
                throw new InvalidOperationException("CreatePseudoConsole failed with HRESULT 0x" + hr.ToString("x8"));
            reader = new OutputReader(output);
            output = IntPtr.Zero;
            wrapper = Launch(sudo, args, console, conInput, conOutput);
            Release(ref conInput);
            Release(ref conOutput);
            Release(ref wrapper.Thread);
            long wrapperStart = CreationTime(wrapper.Process);

            bool pending = eventName != "none";
            bool delivered = false;
            long readyAt = -1;
            string expectedPath = Path.GetFullPath(args[0]);

            while (true)
            {
                reader.CheckError();
                bool wrapperActive = Active(wrapper.Process);
                if (target == IntPtr.Zero && wrapperActive)
                    target = FindTarget(wrapper.Id, wrapperStart, expectedPath, out targetId, out canTerminate);
                bool targetActive = target != IntPtr.Zero && Active(target);
                if (!wrapperActive && !targetActive)
                    break;

                int remaining = Remaining(clock, timeoutMs);
                if (remaining == 0)
                    throw new TimeoutException("sudo or mudo did not exit within " + timeoutMs + " ms; output:\n" + reader.Text());

                if (pending && reader.Ready)
                {
                    if (readyAt < 0)
                        readyAt = clock.ElapsedMilliseconds;
                    if (clock.ElapsedMilliseconds - readyAt >= delayMs)
                    {
                        if (target != IntPtr.Zero && Active(target))
                        {
                            if (eventName == "ctrl-break")
                                delivered = SendBreak(wrapper, wrapperStart, target, targetId, remaining);
                            else if (eventName == "ctrl-c")
                            {
                                uint written;
                                if (WriteFile(input, new byte[] { 3 }, 1, out written, IntPtr.Zero))
                                {
                                    if (written != 1)
                                        throw new IOException("pseudoconsole did not accept the ctrl-c input byte");
                                    delivered = true;
                                }
                                else
                                {
                                    Win32Exception error = Error("write ctrl-c to pseudoconsole input");
                                    if (Active(target))
                                        throw error;
                                }
                            }
                            else
                            {
                                closer = StartClose(ref console);
                                delivered = true;
                            }
                            pending = false;
                        }
                        else if (target != IntPtr.Zero || !wrapperActive)
                            pending = false;
                    }
                }
                Thread.Sleep(Math.Min(10, remaining));
            }

            Release(ref input);
            if (closer == null)
                closer = StartClose(ref console);
            if (!closer.Join(Remaining(clock, timeoutMs)))
                throw new TimeoutException("ClosePseudoConsole did not return before the timeout");
            if (!reader.Join(Remaining(clock, timeoutMs)))
                throw new TimeoutException("pseudoconsole output did not reach end of stream before the timeout");
            reader.CheckError();
            int sudoExit = ExitCode(wrapper.Process);
            int? mudoExit = target == IntPtr.Zero ? (int?)null : ExitCode(target);
            completed = true;
            return new InterruptResult(sudoExit, mudoExit, delivered, reader.Text());
        }
        finally
        {
            Release(ref input);
            Release(ref conInput);
            Release(ref conOutput);
            Release(ref output);
            if (!completed)
            {
                if (canTerminate)
                    Stop(target);
                Stop(wrapper.Process);
                if (console != IntPtr.Zero)
                    closer = StartClose(ref console);
                bool closed = closer == null || closer.Join(CleanupMs);
                if (reader != null)
                    reader.Stop();
                if (!closed)
                    closer.Join(CleanupMs);
            }
            Release(ref target);
            Release(ref wrapper.Thread);
            Release(ref wrapper.Process);
        }
    }

    private static ProcessInfo Launch(string sudo, string[] args, IntPtr console, IntPtr input, IntPtr output)
    {
        StringBuilder command = new StringBuilder(Quote(sudo));
        foreach (string arg in args)
            command.Append(' ').Append(Quote(arg));
        IntPtr size = IntPtr.Zero;
        InitializeProcThreadAttributeList(IntPtr.Zero, 2, 0, ref size);
        if (size == IntPtr.Zero)
            throw Error("size process attribute list");
        StartupInfoEx startup = new StartupInfoEx();
        startup.Info.Size = Marshal.SizeOf(typeof(StartupInfoEx));
        startup.Info.Flags = UseStandardHandles;
        startup.Info.Input = input;
        startup.Info.Output = output;
        startup.Info.Error = output;
        startup.Attributes = Marshal.AllocHGlobal(size);
        IntPtr handles = IntPtr.Zero;
        bool initialized = false;
        try
        {
            Check(InitializeProcThreadAttributeList(startup.Attributes, 2, 0, ref size), "initialize process attribute list");
            initialized = true;
            Check(UpdateProcThreadAttribute(startup.Attributes, 0, new IntPtr(PseudoconsoleAttribute), console,
                new IntPtr(IntPtr.Size), IntPtr.Zero, IntPtr.Zero), "set pseudoconsole process attribute");
            // sudo forwards redirected streams separately from the console connection.
            Check(SetHandleInformation(input, Inheritable, Inheritable), "make test input inheritable");
            Check(SetHandleInformation(output, Inheritable, Inheritable), "make test output inheritable");
            handles = Marshal.AllocHGlobal(2 * IntPtr.Size);
            Marshal.WriteIntPtr(handles, input);
            Marshal.WriteIntPtr(handles, IntPtr.Size, output);
            Check(UpdateProcThreadAttribute(startup.Attributes, 0, new IntPtr(HandleListAttribute), handles,
                new IntPtr(2 * IntPtr.Size), IntPtr.Zero, IntPtr.Zero), "restrict inherited handles to test pipes");
            ProcessInfo process;
            Check(CreateProcessW(sudo, command, IntPtr.Zero, IntPtr.Zero, true, ExtendedStartupInfoPresent,
                IntPtr.Zero, null, ref startup, out process), "launch " + sudo + " in pseudoconsole");
            return process;
        }
        finally
        {
            if (initialized)
                DeleteProcThreadAttributeList(startup.Attributes);
            if (handles != IntPtr.Zero)
                Marshal.FreeHGlobal(handles);
            Marshal.FreeHGlobal(startup.Attributes);
        }
    }

    private static bool AbsolutePath(string path)
    {
        if (String.IsNullOrEmpty(path))
            return false;
        return path.StartsWith(@"\\", StringComparison.Ordinal) ||
            (path.Length >= 3 && path[1] == ':' && (path[2] == '\\' || path[2] == '/'));
    }

    private static string Quote(string value)
    {
        if (value == null || value.IndexOf('\0') >= 0)
            throw new ArgumentException("process arguments must be non-null and contain no nul characters");
        StringBuilder quoted = new StringBuilder("\"");
        int slashes = 0;
        foreach (char ch in value)
        {
            if (ch == '\\')
                slashes++;
            else
            {
                quoted.Append('\\', ch == '"' ? 2 * slashes + 1 : slashes).Append(ch);
                slashes = 0;
            }
        }
        return quoted.Append('\\', 2 * slashes).Append('"').ToString();
    }

    private static bool SendBreak(ProcessInfo wrapper, long wrapperStart, IntPtr target, uint targetId, int remaining)
    {
        uint self = GetCurrentProcessId();
        uint originalId = 0;
        IntPtr original = IntPtr.Zero;
        uint[] originalClients = ConsoleClients(true);
        uint[] stdKinds = { unchecked((uint)-10), unchecked((uint)-11), unchecked((uint)-12) };
        IntPtr[] stdHandles = Array.ConvertAll<uint, IntPtr>(stdKinds, GetStdHandle);
        bool[] redirected = new bool[stdKinds.Length];
        for (int i = 0; i < stdKinds.Length; i++)
        {
            uint mode;
            redirected[i] = !GetConsoleMode(stdHandles[i], out mode);
        }
        int observed = 0;
        ControlHandler ignoreBreak = delegate(uint type)
        {
            if (type != CtrlBreakEvent)
                return false;
            Interlocked.Exchange(ref observed, 1);
            return true;
        };
        bool detached = false;
        bool attached = false;
        Stopwatch clock = Stopwatch.StartNew();
        try
        {
            foreach (uint pid in originalClients)
            {
                if (pid == self)
                    continue;
                original = OpenProcess(ObserveProcess, false, pid);
                if (original != IntPtr.Zero)
                {
                    originalId = pid;
                    break;
                }
            }
            if (originalClients.Length != 0 && original == IntPtr.Zero)
                throw new InvalidOperationException("ctrl-break requires a detached host or a live peer in the host console");
            if (!Active(target))
                return false;
            if (!Active(wrapper.Process))
                throw new InvalidOperationException("cannot verify the pseudoconsole for ctrl-break after sudo exited");
            Check(FreeConsole(), "detach from the host console for ctrl-break");
            detached = true;
            if (!AttachConsole(wrapper.Id))
            {
                int error = Marshal.GetLastWin32Error();
                if (!Active(target))
                    return false;
                throw Error("attach to the sudo pseudoconsole for ctrl-break", error);
            }
            attached = true;
            uint[] clients = ConsoleClients(false);
            Dictionary<uint, uint> parents = null;
            foreach (uint pid in clients)
            {
                if (pid == self || pid == wrapper.Id || pid == targetId)
                    continue;
                if (parents == null)
                    parents = SnapshotParents(null, null);
                uint parent;
                IntPtr client = OpenProcess(ObserveProcess, false, pid);
                try
                {
                    if (client != IntPtr.Zero && parents.TryGetValue(pid, out parent) &&
                        DescendsFrom(parent, CreationTime(client), wrapper.Id, wrapperStart, parents))
                        continue;
                    throw new InvalidOperationException("refusing to broadcast ctrl-break with an unrelated console client: " + pid);
                }
                finally { Release(ref client); }
            }
            uint[] currentClients = ConsoleClients(false);
            foreach (uint pid in currentClients)
                if (Array.IndexOf(clients, pid) < 0)
                    throw new InvalidOperationException("console client joined while verifying ctrl-break recipients: " + pid);
            if (!Active(target))
                return false;
            if (Array.IndexOf(currentClients, targetId) < 0 || Array.IndexOf(currentClients, wrapper.Id) < 0 ||
                Array.IndexOf(currentClients, self) < 0)
                throw new InvalidOperationException("sudo, mudo and the controller must share the isolated console for ctrl-break");
            Check(SetConsoleCtrlHandler(ignoreBreak, true), "install local ctrl-break handler");
            if (!Active(target))
                return false;
            if (!GenerateConsoleCtrlEvent(CtrlBreakEvent, 0))
            {
                Win32Exception error = Error("broadcast ctrl-break in the isolated console");
                if (!Active(target))
                    return false;
                throw error;
            }
            // keep the local handler installed until the asynchronous broadcast reaches this process.
            while (Interlocked.CompareExchange(ref observed, 0, 0) == 0)
            {
                if (Remaining(clock, remaining) == 0)
                    throw new TimeoutException("the local console handler did not acknowledge ctrl-break");
                Thread.Sleep(1);
            }
            return true;
        }
        finally
        {
            try
            {
                if (attached)
                    Check(FreeConsole(), "detach from the isolated pseudoconsole after ctrl-break");
                if (detached && original != IntPtr.Zero)
                    Check(AttachConsole(originalId), "reattach to the original host console after ctrl-break");
            }
            finally
            {
                if (detached)
                    for (int i = 0; i < stdKinds.Length; i++)
                        if (redirected[i])
                            SetStdHandle(stdKinds[i], stdHandles[i]);
                Release(ref original);
                GC.KeepAlive(ignoreBreak);
            }
        }
    }

    private static uint[] ConsoleClients(bool allowDetached)
    {
        uint[] pids = new uint[16];
        uint count = GetConsoleProcessList(pids, (uint)pids.Length);
        if (count == 0 && allowDetached && Marshal.GetLastWin32Error() == 6)
            return new uint[0];
        if (count > pids.Length && count <= 4096)
        {
            pids = new uint[count];
            count = GetConsoleProcessList(pids, (uint)pids.Length);
        }
        if (count == 0)
            throw Error("query console client process ids");
        if (count > pids.Length)
            throw new InvalidOperationException("console client list exceeds the available buffer");
        Array.Resize(ref pids, (int)count);
        return pids;
    }

    private static Thread StartClose(ref IntPtr console)
    {
        IntPtr handle = console;
        // older windows builds block here while the output pipe is still being drained.
        Thread closer = new Thread(new ThreadStart(delegate { ClosePseudoConsole(handle); }));
        closer.IsBackground = true;
        closer.Start();
        console = IntPtr.Zero;
        return closer;
    }

    private static int Remaining(Stopwatch clock, int timeout)
    {
        return (int)Math.Max(0, timeout - clock.ElapsedMilliseconds);
    }

    private static long CreationTime(IntPtr process)
    {
        long created, exited, kernel, user;
        Check(GetProcessTimes(process, out created, out exited, out kernel, out user), "query process creation time");
        return created;
    }

    private static bool Active(IntPtr process)
    {
        uint status = WaitForSingleObject(process, 0);
        if (status != 0 && status != WaitTimeout)
            throw Error("check process state");
        return status == WaitTimeout;
    }

    private static int ExitCode(IntPtr process)
    {
        uint status;
        Check(GetExitCodeProcess(process, out status), "read process exit status");
        return unchecked((int)status);
    }

    private static void Stop(IntPtr process)
    {
        if (process != IntPtr.Zero && WaitForSingleObject(process, 0) == WaitTimeout && TerminateProcess(process, 1))
            WaitForSingleObject(process, CleanupMs);
    }

    private static void Release(ref IntPtr handle)
    {
        if (handle != IntPtr.Zero)
        {
            CloseHandle(handle);
            handle = IntPtr.Zero;
        }
    }

    private static Win32Exception Error(string action)
    {
        return Error(action, Marshal.GetLastWin32Error());
    }

    private static Win32Exception Error(string action, int code)
    {
        return new Win32Exception(code, action + ": " + new Win32Exception(code).Message);
    }

    private static void Check(bool success, string action)
    {
        if (!success)
            throw Error(action);
    }

}
