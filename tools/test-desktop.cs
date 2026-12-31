// Run modal UI tests on a test-only desktop so menu positioning and dialogs
// cannot intercept the user's mouse or keyboard. Never switch desktops.
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

namespace FerrumTest {
    public static class TestDesktop {
        [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
        struct Startup {
            public int cb;
            public string reserved, desktop, title;
            public int x, y, width, height, columns, rows, attributes, flags;
            public short show, reserved2;
            public IntPtr bytes, input, output, error;
        }
        [StructLayout(LayoutKind.Sequential)]
        struct Child { public IntPtr process, thread; public int pid, tid; }

        [DllImport("user32",CharSet=CharSet.Unicode,SetLastError=true)]
        static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, uint rights, IntPtr security);
        [DllImport("user32",SetLastError=true)] static extern bool CloseDesktop(IntPtr desktop);
        [DllImport("user32")] static extern IntPtr GetThreadDesktop(int tid);
        [DllImport("user32",CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr handle,int index,StringBuilder buffer,int bytes,out int used);
        [DllImport("kernel32")] static extern int GetCurrentThreadId();
        [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32")] static extern uint WaitForSingleObject(IntPtr handle,uint ms);
        [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr process,out int code);
        [DllImport("kernel32",CharSet=CharSet.Unicode,SetLastError=true)]
        static extern bool CreateProcess(string program,StringBuilder command,IntPtr procAttr,IntPtr threadAttr,
            bool inherit,int flags,IntPtr environment,string directory,ref Startup startup,out Child result);

        public static bool IsCurrent(string name) {
            var text = new StringBuilder(128);
            int bytes;
            return GetUserObjectInformation(GetThreadDesktop(GetCurrentThreadId()), 2, text, 256, out bytes)
                && text.ToString() == name;
        }

        public static int Run(string name, string program, string arguments, string directory) {
            // DESKTOP_READOBJECTS | CREATEWINDOW | ENUMERATE | WRITEOBJECTS.
            var desktop=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0xc3,IntPtr.Zero);
            if(desktop==IntPtr.Zero) throw new Win32Exception();
            try {
                var info = new Startup { cb=Marshal.SizeOf(typeof(Startup)), desktop=name, flags=1, show=0 };
                var cmd = new StringBuilder("\""+program+"\" "+arguments);
                Child child;
                if(!CreateProcess(program,cmd,IntPtr.Zero,IntPtr.Zero,false,0x08000000,IntPtr.Zero,directory,ref info,out child))
                    throw new Win32Exception();
                CloseHandle(child.thread);
                try {
                    if(WaitForSingleObject(child.process,120000)!=0) throw new TimeoutException("Test worker "+child.pid+" did not finish.");
                    int code;
                    if(!GetExitCodeProcess(child.process,out code)) throw new Win32Exception();
                    return code;
                } finally { CloseHandle(child.process); }
            } finally { CloseDesktop(desktop); }
        }
    }
}
