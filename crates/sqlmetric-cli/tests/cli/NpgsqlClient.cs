// Asks sqlmetric dev what Power BI Desktop and Excel ask through Npgsql 4.0.17, the version they
// bundle, and prints each answer as CSV with every field quoted, as the Rust tests print the rows
// they read.
//
// Usage: `dotnet run NpgsqlClient.cs -- <port> <step> [arguments]`, where the step is `tables`,
// `columns <table>`, `query <sql>`, `zoned <time zone> <sql>`, which connects with that Timezone,
// sent as the TimeZone startup parameter, `prepared <sql> <text parameter>...` or
// `pooled <sql> <sql>`; a prepared statement names its parameters @p1, @p2, ...
#:package Npgsql@4.0.17

using System.Data;
using System.Text;
using Npgsql;

var url = $"Host=127.0.0.1;Port={args[0]};Database=sqlmetric;Username=analyst;SSL Mode=Disable";
if (args[1] == "zoned")
{
    url += $";Timezone={args[2]}";
}
using var connection = new NpgsqlConnection(url);
connection.Open();
switch (args[1])
{
    case "tables":
        // Npgsql's queries have no ORDER BY, so rows are printed sorted, as the other drivers list them.
        var tables = connection.GetSchema("Tables", new[] { null, "public" });
        tables.DefaultView.Sort = "table_name";
        PrintSchema(tables.DefaultView.ToTable(), "table_name");
        break;
    case "columns":
        var columns = connection.GetSchema("Columns", new[] { null, "public", args[2] });
        columns.DefaultView.Sort = "ordinal_position";
        PrintSchema(columns.DefaultView.ToTable(), "column_name", "data_type");
        break;
    case "query":
        using (var command = new NpgsqlCommand(args[2], connection))
        using (var rows = command.ExecuteReader())
        {
            PrintRows(rows);
        }
        break;
    case "zoned":
        using (var command = new NpgsqlCommand(args[3], connection))
        using (var rows = command.ExecuteReader())
        {
            PrintRows(rows);
        }
        break;
    case "prepared":
        using (var command = new NpgsqlCommand(args[2], connection))
        {
            for (var index = 3; index < args.Length; index++)
            {
                command.Parameters.AddWithValue($"p{index - 2}", args[index]);
            }
            command.Prepare();
            using var rows = command.ExecuteReader();
            PrintRows(rows);
        }
        break;
    case "pooled":
        // Power BI's connections come from Npgsql's pool: closing one returns it to the pool with
        // a reset pending, which Npgsql sends as DISCARD ALL before the reopened connection's next
        // command. The first statement runs before the close, the second's rows are printed after.
        using (var command = new NpgsqlCommand(args[2], connection))
        {
            command.ExecuteNonQuery();
        }
        connection.Close();
        connection.Open();
        using (var command = new NpgsqlCommand(args[3], connection))
        using (var rows = command.ExecuteReader())
        {
            PrintRows(rows);
        }
        break;
    default:
        throw new ArgumentException($"unknown step {args[1]}");
}

// Every column of `rows`, under the names the server gave them.
static void PrintRows(NpgsqlDataReader rows)
{
    var labels = Enumerable.Range(0, rows.FieldCount).Select(rows.GetName).ToArray();
    var text = new StringBuilder(Line(labels));
    while (rows.Read())
    {
        text.Append(Line(Enumerable.Range(0, rows.FieldCount)
            .Select(index => rows.IsDBNull(index) ? null : Text(rows.GetValue(index)))
            .ToArray()));
    }
    Console.Write(text);
}

// `value` as PostgreSQL prints it: timestamps as yyyy-MM-dd HH:mm:ss, numbers with a decimal point.
static string? Text(object value) => value switch
{
    DateTime moment => moment.ToString("yyyy-MM-dd HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture),
    _ => Convert.ToString(value, System.Globalization.CultureInfo.InvariantCulture),
};

// The `columns` of `table`: a header line, then one line per row in the order the schema gave them.
static void PrintSchema(DataTable table, params string[] columns)
{
    var text = new StringBuilder(Line(columns));
    foreach (DataRow row in table.Rows)
    {
        text.Append(Line(columns.Select(column => row.IsNull(column) ? null : row[column].ToString()).ToArray()));
    }
    Console.Write(text);
}

// One CSV line; NULL is an empty field.
static string Line(string?[] fields) =>
    string.Join(",", fields.Select(field => field is null ? "" : $"\"{field.Replace("\"", "\"\"")}\"")) + "\n";
