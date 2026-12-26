package io.seedpipe.tv;

import static io.seedpipe.tv.Tests.check;
import static io.seedpipe.tv.Tests.eq;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.List;

final class DonateTest {
    private DonateTest() {}

    /** The codes on the TV and the README lead to the same places. */
    static void testTheReadmesListEveryAddress() throws Exception {
        for (String file : System.getProperty("readmes").split(":")) {
            String readme = Files.readString(Path.of(file));
            check(readme.contains("(" + Donate.YOOMONEY.url() + ")"), file + " links ЮMoney");
            check(readme.contains("(" + Donate.KO_FI.url() + ")"), file + " links Ko-fi");
        }
        String english = Files.readString(Path.of(System.getProperty("readmes").split(":")[0]));
        eq("https://github.com/lieranderl/seedpipe#support-the-project", Donate.CRYPTO.url());
        check(english.contains("\n## Support the project\n"), "the heading the crypto code opens");
    }

    static void testEveryLanguageOffersAllOfThem() {
        for (I18n.Language language : I18n.Language.values()) {
            List<Donate.Method> methods = Donate.methods(language);
            eq(3, methods.size());
            eq(3, new HashSet<>(methods).size());
            eq(language == I18n.Language.RU ? Donate.YOOMONEY : Donate.KO_FI, methods.get(0));
        }
    }
}
