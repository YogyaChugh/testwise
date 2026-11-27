package sample.base;

public final class Strings {
    private Strings() {}

    /** "ada lovelace" becomes "AL". */
    public static String initials(String name) {
        StringBuilder out = new StringBuilder();
        for (String word : name.trim().split("\s+")) {
            out.append(Character.toUpperCase(word.charAt(0)));
        }
        return out.toString();
    }
}
