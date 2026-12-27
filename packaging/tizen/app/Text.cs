using System.Collections.Generic;
using System.Globalization;

namespace Seedpipe
{
    // What the screen says, in English and Russian.
    internal static class Text
    {
        private static readonly bool Russian = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ru";

        private static readonly Dictionary<string, (string en, string ru)> All = new Dictionary<string, (string, string)>
        {
            ["checking"] = ("Checking…", "Проверяем…"),
            ["stopped"] = ("Stopped", "Остановлен"),
            ["starting"] = ("Starting…", "Запускается…"),
            ["stopping"] = ("Stopping…", "Останавливается…"),
            ["running"] = ("Running", "Работает"),
            ["crashed"] = ("The server went away by itself", "Сервер остановился сам"),
            ["crashedNote"] = ("The TV may have closed it to free memory.", "Возможно, телевизор закрыл его, чтобы освободить память."),
            ["stuck"] = ("The server does not answer", "Сервер не отвечает"),
            ["foreign"] = ("Another program uses port 7373", "Порт 7373 занят другой программой"),
            ["foreignNote"] = ("If this is an earlier installation of Seedpipe, unplug the TV for 10 seconds and open the app again.",
                "Если это прежняя установка Seedpipe, выключите телевизор из розетки на 10 секунд и откройте приложение снова."),
            ["failed"] = ("The server did not start", "Сервер не запустился"),
            ["service"] = ("The TV did not start the app's service", "Телевизор не запустил службу приложения"),
            ["no-exec"] = ("The TV does not let the app run the server.", "Телевизор не даёт приложению запустить сервер."),
            ["launch"] = ("The server stopped right after its start.", "Сервер остановился сразу после запуска."),
            ["start"] = ("Start", "Запустить"),
            ["stop"] = ("Stop", "Остановить"),
            ["lampa"] = ("Plugin address for Lampa on this TV", "Адрес плагина для Lampa на этом телевизоре"),
            ["console"] = ("Web console, from a phone or computer on the same network", "Веб-консоль: откройте на телефоне или компьютере в той же сети"),
            ["noNetwork"] = ("no network", "нет сети"),
            ["token"] = ("Token to sign in to the console", "Токен для входа в консоль"),
            ["scan"] = ("Point your phone's camera here to open the web console", "Наведите камеру телефона: откроется веб-консоль"),
            ["once"] = ("One-time code for one phone or computer. For another, select New code.",
                "Одноразовый код для одного телефона или компьютера. Для другого выберите «Новый код»."),
            ["newCode"] = ("New code", "Новый код"),
            ["memory"] = ("Memory used by the server", "Сервер занимает в памяти"),
            ["megabytes"] = ("MB", "МБ"),
            ["ask"] = ("{0} asks for access.\nFrom: {1}\nIt can then manage torrents and settings. Allow it only if you asked for it and it shows the number {2}.",
                "{0} просит доступ.\nОткуда: {1}\nПриложение сможет управлять торрентами и настройками. Разрешайте, только если вы сами это начали и приложение показывает число {2}."),
            ["thisTv"] = ("this TV", "этот телевизор"),
            ["allow"] = ("Allow", "Разрешить"),
            ["deny"] = ("Don't allow", "Не разрешать"),
            ["hint"] = ("You can leave this app: the server goes on. After the TV was switched off, open the app again.",
                "Приложение можно закрыть: сервер продолжит работать. После выключения телевизора откройте приложение снова.")
        };

        public static string Of(string name)
        {
            return All.TryGetValue(name, out var text) ? (Russian ? text.ru : text.en) : name;
        }
    }
}
