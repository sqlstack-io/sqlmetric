import java.sql.Connection;
import java.sql.DatabaseMetaData;
import java.sql.DriverManager;
import java.sql.PreparedStatement;
import java.sql.ResultSet;
import java.sql.ResultSetMetaData;
import java.sql.SQLException;
import java.sql.Statement;
import java.util.Arrays;

/**
 * Asks sqlmetric dev what Metabase asks through pgjdbc, and prints each answer as CSV with every
 * field quoted, as the Rust tests print the rows they read.
 *
 * <p>Usage: {@code java -cp postgresql.jar PgjdbcClient.java <port> <step> [arguments]}, where the
 * step is {@code tables}, {@code columns <table>}, {@code query <sql>},
 * {@code prepared <sql> <text parameter>...} or {@code binary <sql>}, which reads its rows in
 * binary, {@code numeric} included, from its first execution.
 */
public class PgjdbcClient {
    public static void main(String[] args) throws SQLException {
        String url = "jdbc:postgresql://127.0.0.1:" + args[0] + "/sqlmetric?user=analyst&sslmode=disable";
        if (args[1].equals("binary")) {
            url += "&prepareThreshold=-1&binaryTransferEnable=NUMERIC";
        }
        try (Connection connection = DriverManager.getConnection(url)) {
            DatabaseMetaData catalog = connection.getMetaData();
            switch (args[1]) {
                case "tables" -> print(
                        catalog.getTables(null, "public", "%", new String[] {"TABLE", "VIEW"}),
                        "TABLE_NAME");
                case "columns" -> print(
                        catalog.getColumns(null, "public", args[2], "%"), "COLUMN_NAME", "TYPE_NAME");
                case "query" -> {
                    try (Statement statement = connection.createStatement()) {
                        print(statement.executeQuery(args[2]));
                    }
                }
                case "prepared" -> {
                    try (PreparedStatement statement = connection.prepareStatement(args[2])) {
                        String[] parameters = Arrays.copyOfRange(args, 3, args.length);
                        for (int index = 0; index < parameters.length; index++) {
                            statement.setString(index + 1, parameters[index]);
                        }
                        print(statement.executeQuery());
                    }
                }
                case "binary" -> {
                    try (PreparedStatement statement = connection.prepareStatement(args[2])) {
                        print(statement.executeQuery());
                    }
                }
                default -> throw new IllegalArgumentException("unknown step " + args[1]);
            }
        }
    }

    /** Every column of {@code rows}, under the labels the server gave them. */
    private static void print(ResultSet rows) throws SQLException {
        ResultSetMetaData columns = rows.getMetaData();
        String[] labels = new String[columns.getColumnCount()];
        for (int index = 0; index < labels.length; index++) {
            labels[index] = columns.getColumnLabel(index + 1);
        }
        StringBuilder text = new StringBuilder(line(labels));
        while (rows.next()) {
            String[] values = new String[labels.length];
            for (int index = 0; index < labels.length; index++) {
                values[index] = rows.getString(index + 1);
            }
            text.append(line(values));
        }
        System.out.print(text);
    }

    /** The {@code columns} of {@code rows}: a header line, then one line per row; NULL is an empty field. */
    private static void print(ResultSet rows, String... columns) throws SQLException {
        StringBuilder text = new StringBuilder(line(columns));
        while (rows.next()) {
            String[] values = new String[columns.length];
            for (int index = 0; index < columns.length; index++) {
                values[index] = rows.getString(columns[index]);
            }
            text.append(line(values));
        }
        System.out.print(text);
    }

    private static String line(String[] fields) {
        StringBuilder line = new StringBuilder();
        for (int index = 0; index < fields.length; index++) {
            if (index > 0) {
                line.append(',');
            }
            if (fields[index] != null) {
                line.append('"').append(fields[index].replace("\"", "\"\"")).append('"');
            }
        }
        return line.append('\n').toString();
    }
}
