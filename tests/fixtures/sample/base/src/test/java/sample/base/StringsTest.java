package sample.base;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

public class StringsTest {
    @Test
    public void initialsOfTwoWords() {
        assertEquals("AL", Strings.initials("ada lovelace"));
    }

    @Test
    public void initialsIgnoreExtraSpaces() {
        assertEquals("GH", Strings.initials("  grace   hopper "));
    }
}
