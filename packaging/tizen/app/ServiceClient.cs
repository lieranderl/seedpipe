using System;
using System.IO;
using System.Net.Http;
using System.Text.Json;
using System.Threading.Tasks;

namespace Seedpipe
{
    // Asks the package's service, which is another process of the same package.
    internal sealed class ServiceClient
    {
        private const string Address = "http://127.0.0.1:7374";
        private readonly HttpClient http = new HttpClient(new HttpClientHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(100) };
        private readonly string keyFile;

        // Why the last question had no answer.
        public string Problem { get; private set; } = "";

        public ServiceClient(string dataDir)
        {
            keyFile = Path.Combine(dataDir, "control-key");
        }

        // The answer, or null when the service is not there (yet).
        public async Task<JsonElement?> Ask(string method, string target)
        {
            try
            {
                using (var request = new HttpRequestMessage(new HttpMethod(method), Address + target))
                {
                    request.Headers.TryAddWithoutValidation("X-Seedpipe-Key", File.ReadAllText(keyFile));
                    using (var response = await http.SendAsync(request))
                    {
                        if (!response.IsSuccessStatusCode)
                        {
                            Problem = "HTTP " + (int)response.StatusCode;
                            return null;
                        }
                        using (var json = JsonDocument.Parse(await response.Content.ReadAsStringAsync()))
                            return json.RootElement.Clone();
                    }
                }
            }
            catch (Exception e) when (e is HttpRequestException || e is OperationCanceledException || e is IOException ||
                e is JsonException || e is UnauthorizedAccessException)
            {
                Problem = e.GetType().Name + ": " + e.Message;
                return null;
            }
        }
    }
}
