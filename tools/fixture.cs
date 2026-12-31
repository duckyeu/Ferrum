// Local, test-only HTTP fixture. Never shipped in the browser or installed as a service.
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

namespace FerrumTest {
    public sealed class Fixture : IDisposable {
        readonly TcpListener listener = new TcpListener(IPAddress.Loopback, 0);
        readonly Dictionary<string,int> requests = new Dictionary<string,int>();
        readonly Thread worker;
        volatile bool stopping;
        public readonly string Origin;

        public Fixture() {
            listener.Start();
            Origin = "http://127.0.0.1:" + ((IPEndPoint)listener.LocalEndpoint).Port;
            worker = new Thread(Run) { IsBackground = true };
            worker.Start();
        }
        public void Dispose() {
            stopping = true;
            listener.Stop();
            worker.Join(3000);
        }
        public int Count(string path) {
            lock(requests) {
                int n;
                return requests.TryGetValue(path, out n) ? n : 0;
            }
        }
        void Run() {
            try {
                while(!stopping) {
                    var client = listener.AcceptTcpClient();
                    ThreadPool.QueueUserWorkItem(Serve, client);
                }
            } catch (SocketException) { if (!stopping) throw; }
              catch (ObjectDisposedException) { if (!stopping) throw; }
        }
        void Serve(object client) {
            try {
                using(var socket = (TcpClient)client) {
                    socket.ReceiveTimeout = 4000;
                    socket.SendTimeout = 4000;
                    var stream = socket.GetStream();
                    var reader = new StreamReader(stream, Encoding.ASCII);
                    var line = reader.ReadLine();
                    if (String.IsNullOrEmpty(line)) return;
                    string[] parts = line.Split(' ');
                    if (parts.Length != 3) return;
                    string path = parts[1];
                    int length = 0;
                    while (!String.IsNullOrEmpty(line=reader.ReadLine())) {
                        if (line.StartsWith("Content-Length:",StringComparison.OrdinalIgnoreCase))
                            Int32.TryParse(line.Substring(15).Trim(),out length);
                    }
                    if (length < 0 || length > 1024) return;
                    if (length > 0) reader.ReadBlock(new char[length], 0, length);
                    int n;
                    lock(requests) {
                        n = Count(path) + 1;
                        requests[path] = n;
                        var methodPath = parts[0] + " " + path;
                        requests[methodPath] = Count(methodPath) + 1;
                    }
                    // Closing without a response exercises a failed, real POST.
                    if (path == "/lost" && parts[0] == "POST") return;
                    if (path == "/redirect") {
                        byte[] redirect = Encoding.ASCII.GetBytes("HTTP/1.1 302 Found\r\nConnection: close\r\nLocation: /one\r\nContent-Length: 0\r\n\r\n");
                        stream.Write(redirect,0,redirect.Length);
                        return;
                    }
                    string body = Page(path, parts[0], n);
                    string headers = body == null ? "404 Not Found" : "200 OK";
                    var bytes = Encoding.UTF8.GetBytes(body ?? "");
                    var head = Encoding.ASCII.GetBytes("HTTP/1.1 "+headers+"\r\nConnection: close\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: " + bytes.Length + "\r\n\r\n");
                    stream.Write(head,0,head.Length);
                    stream.Write(bytes,0,bytes.Length);
                }
            } catch (IOException) { /* Reload, stop or browser shutdown. */ }
              catch (SocketException) { }
        }
        string Page(string path, string method, int n) {
            const string html = "<!doctype html><meta charset=utf-8><title>Loading</title><style>body{background:#124658;color:#fff;font:32px Segoe UI}</style><main>Ferrum integration test</main>";
            switch(path) {
                case "/input": return html+"<button style='position:fixed;inset:0;width:100%;height:100%' onclick=\"document.title='Page received click'\">Click this page</button><script>document.title='Ready for input'</script>";
                case "/one": return html+"<script>document.title='First rendered';</script>";
                case "/two": return html+"<script>document.title='Second rendered';</script>";
                case "/storage": return html+"<script>document.title=localStorage.test||'Isolated storage';localStorage.test='Saved storage'</script>";
                case "/post": return html+"<form method=post action='/receipt'><input type=hidden name=sample value=mock></form><script>document.forms[0].submit()</script>";
                case "/receipt": return html+"<script>document.title='"+(method=="POST"?"Posted":"Replayed")+"' </script>";
                case "/unsent": return html+"<form method=post action='/lost'><input type=hidden name=sample value=mock></form><script>document.forms[0].submit()</script>";
                case "/lost": return html+"<script>document.title='Unexpected GET'</script>";
                case "/dirty": return html+"<button style='position:fixed;inset:0;width:100%;height:100%' onclick=\"onbeforeunload=e=>{e.preventDefault();e.returnValue=true};document.title='Edited'\">Edit</button><script>document.title='Edit page'</script>";
                case "/same": return html+"<script>addEventListener('popstate',()=>{document.title='Went back'});history.pushState('new','',location.href);document.title='Same URL'</script>";
                case "/internal": return html+"<script>document.title='Restricted origin';setTimeout(()=>{location.href='ferrum://settings'},50)</script>";
                case "/memory": return html+"<script>window.retained=new Uint8Array(64*1024*1024);retained.fill(7);document.title='Allocated "+n+"'</script>";
                case "/frame": return html+"<iframe src='"+Origin.Replace("127.0.0.1","localhost")+"/child'></iframe><script>addEventListener('message',e=>{if(e.data==='child ready')document.title='Subframe loaded'});</script>";
                case "/child": return html+"<script>parent.postMessage('child ready','*')</script>";
                default: return null;
            }
        }
    }
}
