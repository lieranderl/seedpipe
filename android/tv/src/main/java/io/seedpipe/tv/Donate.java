package io.seedpipe.tv;

import java.util.List;

/**
 * The ways to support the project, as the README's "Support the project" lists them. Crypto goes by
 * the README itself: an installed app keeps what it was built with, and a transfer to an address no
 * longer in use is lost.
 */
final class Donate {
    /** {@code hint} is an {@link I18n} key, and so is {@code name} except for the names of services. */
    record Method(String name, String hint, String url) {}

    static final Method YOOMONEY = new Method("ЮMoney", "Russian bank cards and ЮMoney wallets, in roubles.",
            "https://yoomoney.ru/fundraise/1M7MNPHO2G2.261217");
    static final Method KO_FI = new Method("Ko-fi", "Does not take Russian bank cards.",
            "https://ko-fi.com/Y7A52CL4UC");
    static final Method CRYPTO = new Method("Crypto", "USDT, USDC or BTC. Opens the page with the addresses.",
            "https://github.com/lieranderl/seedpipe#support-the-project");

    private Donate() {}

    /** All of them, the likeliest to work for a reader of {@code language} first. */
    static List<Method> methods(I18n.Language language) {
        return language == I18n.Language.RU ? List.of(YOOMONEY, KO_FI, CRYPTO) : List.of(KO_FI, YOOMONEY, CRYPTO);
    }
}
