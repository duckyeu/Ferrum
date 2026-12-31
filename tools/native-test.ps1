# Windows integration harness. Send input and capture pixels only for the test
# browser's exact HWND. No global keyboard hooks, desktop captures or DevTools port.
if (-not ('FerrumTest.Native' -as [type])) {
    Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace FerrumTest {
    public static class Native {
        [DllImport("user32", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr root,IntPtr prev,string type,string title);
        [DllImport("user32")] static extern int GetWindowThreadProcessId(IntPtr window,out int pid);
        [DllImport("user32")] static extern bool SetWindowPos(IntPtr window,IntPtr after,int x,int y,int width,int height,uint flags);
        [DllImport("user32")] static extern bool GetClientRect(IntPtr window,out Rect r);
        [DllImport("user32")] static extern bool GetWindowRect(IntPtr window,out Rect r);
        [DllImport("user32")] public static extern IntPtr GetDlgItem(IntPtr window,int id);
        [DllImport("user32")] static extern bool PrintWindow(IntPtr window, IntPtr dc,uint flags);
        [DllImport("user32")] public static extern int GetDpiForWindow(IntPtr window);
        [DllImport("user32")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
        [DllImport("user32",CharSet=CharSet.Unicode)] static extern bool PostMessage(IntPtr window,int msg,IntPtr wp,IntPtr lp);
        [DllImport("user32",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr window,int msg,IntPtr wp,IntPtr lp,int flags,int ms,out IntPtr result);
        [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window,StringBuilder text,int count);
        [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window,StringBuilder text,int count);
        [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr hwnd);
        [DllImport("user32")] static extern bool EnumChildWindows(IntPtr parent, ChildProc proc, IntPtr ctx);
        delegate bool ChildProc(IntPtr window, IntPtr ctx);
        [StructLayout(LayoutKind.Sequential)] struct Rect { public int left,top,right,bottom; }

        public static IntPtr Find(int pid) { return FindWindow(pid,"Ferrum.BrowserWindow"); }
        public static IntPtr FindWindow(int pid, string className) {
            IntPtr hwnd=IntPtr.Zero;
            while((hwnd=FindWindowEx(IntPtr.Zero,hwnd,className,null))!=IntPtr.Zero) {
                int actual;
                GetWindowThreadProcessId(hwnd,out actual);
                if (pid==actual) return hwnd;
            }
            return IntPtr.Zero;
        }
        public static IntPtr Child(IntPtr window, string name, bool visibleOnly) {
            IntPtr found=IntPtr.Zero;
            EnumChildWindows(window,delegate(IntPtr n,IntPtr ctx){
                var cls=new StringBuilder(128);GetClassName(n,cls,128);
                if (cls.ToString()==name && (!visibleOnly || IsWindowVisible(n))) {
                    found=n;
                    return false;
                }
                return true;
            },IntPtr.Zero);
            return found;
        }
        public static int Width(IntPtr window) {
            IntPtr previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
            try {
                Rect r;
                if(!GetClientRect(window,out r)) throw new Exception("Test window is missing.");
                return r.right*96/GetDpiForWindow(window);
            } finally { SetThreadDpiAwarenessContext(previous); }
        }
        public static string Title(IntPtr window) {
            StringBuilder title = new StringBuilder(512);
            GetWindowText(window,title,512);
            return title.ToString();
        }
        public static string Fields(IntPtr window) {
            var results = new StringBuilder();
            EnumChildWindows(window,delegate(IntPtr n,IntPtr ctx){
                var cls=new StringBuilder(256);GetClassName(n,cls,256);
                Rect r;GetWindowRect(n,out r);
                results.AppendLine(cls+" "+(r.right-r.left)+"x"+(r.bottom-r.top)+" visible="+IsWindowVisible(n));
                return true;
            },IntPtr.Zero);
            return results.ToString();
        }
        public static void Arrange(IntPtr window,int width,int height) {
            IntPtr previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
            try {
                double d=GetDpiForWindow(window)/96.0;
                if(!SetWindowPos(window,IntPtr.Zero,-16000,-16000,(int)(width*d),(int)(height*d),0x54)) throw new Exception("Test window cannot be positioned.");
            } finally { SetThreadDpiAwarenessContext(previous); }
        }
        static IntPtr Send(IntPtr w,int msg,IntPtr wp,IntPtr lp) {
            IntPtr result;
            if(w==IntPtr.Zero || SendMessageTimeout(w,msg,wp,lp,2,3000,out result)==IntPtr.Zero) throw new Exception("Window did not reply.");
            return result;
        }
        static void Post(IntPtr w,int code,long wp,long lp) {
            if(w==IntPtr.Zero || !PostMessage(w,code,new IntPtr(wp),new IntPtr(lp))) throw new Exception("Failed to post to Ferrum.");
        }
        public static void Key(IntPtr window,int code) {
            Post(window,0x100,code,1);
            Post(window,0x101,code,0xc0000001);
        }
        public static void Text(IntPtr window,int id,string text,bool submit) {
            IntPtr edit=GetDlgItem(window,id);
            IntPtr value=Marshal.StringToHGlobalUni(text);
            try {
                if(Send(edit,12,IntPtr.Zero,value)==IntPtr.Zero) throw new Exception("EDIT refused input.");
            } finally { Marshal.FreeHGlobal(value); }
            if(submit) Key(edit,13);
        }
        public static string Address(IntPtr window) {
            var edit=GetDlgItem(window,1001);
            var buf=Marshal.AllocHGlobal(8194*2);
            try {
                var len=Send(edit,13,new IntPtr(8193),buf);
                return Marshal.PtrToStringUni(buf,len.ToInt32());
            } finally { Marshal.FreeHGlobal(buf); }
        }
        public static void Click(IntPtr window,int x,int y,bool middle) {
            int dpi=GetDpiForWindow(window);
            long coord=((y*dpi/96)<<16)|(x*dpi/96);
            Post(window,middle?0x207:0x201,middle?16:1,coord);
            Post(window,middle?0x208:0x202,0,coord);
        }
        public static void Context(IntPtr window,int x,int y) {
            int dpi=GetDpiForWindow(window);
            long coord=((y*dpi/96)<<16)|(x*dpi/96);
            Post(window,0x204,2,coord);
            Post(window,0x205,0,coord);
        }
        public static void DialogButton(IntPtr window, int id) {
            IntPtr button=GetDlgItem(window,id);
            if(button==IntPtr.Zero) throw new Exception("Test dialog has no matching button.");
            Post(button,0xf5,0,0);
        }
        public static void Close(IntPtr window) { Post(window,0x10,0,0); }
        public static void Capture(IntPtr window,string path) {
            IntPtr previous=SetThreadDpiAwarenessContext(new IntPtr(-4));
            try {
                Rect r;
                if (!GetClientRect(window,out r) || r.right<=0 || r.bottom<=0) throw new Exception("Invalid browser client area.");
                using (Bitmap image=new Bitmap(r.right,r.bottom,PixelFormat.Format32bppRgb)) {
                    using (Graphics canvas=Graphics.FromImage(image)) {
                        var dc=canvas.GetHdc();
                        try {
                            if(!PrintWindow(window,dc,3)) throw new Exception("Browser did not paint.");
                        } finally { canvas.ReleaseHdc(dc); }
                    }
                    image.Save(path,ImageFormat.Png);
                }
            } finally { SetThreadDpiAwarenessContext(previous); }
        }
    }
}
'@
}

function Wait-FerrumCondition([scriptblock]$Condition, [string]$Failure, [int]$Seconds=12) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Condition) { return }
        Start-Sleep -Milliseconds 80
    } until ($clock.Elapsed.TotalSeconds -ge $Seconds)
    throw $Failure
}

function Start-FerrumTest([string]$Executable, [string[]]$Arguments) {
    $process = Start-Process -FilePath $Executable -ArgumentList $Arguments -WorkingDirectory (Split-Path -Parent $Executable) -WindowStyle Hidden -PassThru
    Wait-FerrumCondition { $process.HasExited -or [FerrumTest.Native]::Find($process.Id) -ne [IntPtr]::Zero } 'Ferrum did not create its native window.'
    if ($process.HasExited) { throw "Browser exited during startup ($($process.ExitCode))." }
    $window = [FerrumTest.Native]::Find($process.Id)
    [FerrumTest.Native]::Arrange($window,1120,760)
    Wait-FerrumCondition { [FerrumTest.Native]::GetDlgItem($window,1002) -ne [IntPtr]::Zero } 'The native input was not created.'
    return [PSCustomObject]@{ Process=$process; Window=$window }
}

function Stop-FerrumTest($Instance) {
    if (!$Instance) { return }
    $process = $Instance.Process
    if (!$process.HasExited) {
        [FerrumTest.Native]::Close($Instance.Window)
        if (!$process.WaitForExit(15000)) { throw "Browser PID $($process.Id) did not finish its close sequence." }
    }
    if ($process.ExitCode) { throw "Browser exited with code $($process.ExitCode)." }
}
