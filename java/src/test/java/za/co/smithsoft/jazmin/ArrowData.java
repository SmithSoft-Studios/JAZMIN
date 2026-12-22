package za.co.smithsoft.jazmin;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.channels.Channels;
import java.nio.charset.StandardCharsets;
import java.time.OffsetDateTime;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Map;

import org.apache.arrow.memory.BufferAllocator;
import org.apache.arrow.memory.RootAllocator;
import org.apache.arrow.vector.BigIntVector;
import org.apache.arrow.vector.BitVector;
import org.apache.arrow.vector.FieldVector;
import org.apache.arrow.vector.Float8Vector;
import org.apache.arrow.vector.TimeStampMilliTZVector;
import org.apache.arrow.vector.VarBinaryVector;
import org.apache.arrow.vector.VarCharVector;
import org.apache.arrow.vector.VectorLoader;
import org.apache.arrow.vector.VectorSchemaRoot;
import org.apache.arrow.vector.VectorUnloader;
import org.apache.arrow.vector.complex.ListVector;
import org.apache.arrow.vector.complex.StructVector;
import org.apache.arrow.vector.ipc.ArrowStreamWriter;
import org.apache.arrow.vector.ipc.message.ArrowRecordBatch;
import org.apache.arrow.vector.types.FloatingPointPrecision;
import org.apache.arrow.vector.types.TimeUnit;
import org.apache.arrow.vector.types.pojo.ArrowType;
import org.apache.arrow.vector.types.pojo.Field;
import org.apache.arrow.vector.types.pojo.FieldType;
import org.apache.arrow.vector.types.pojo.Schema;

/**
 * Rows as Arrow IPC data for the tests, made with Apache Arrow as a user of the library would: the plain Arrow type
 * for each column type, and values as the conformance suite writes them (its README, "Values").
 */
final class ArrowData {
    private static final BufferAllocator ALLOCATOR = new RootAllocator();

    private ArrowData() {
    }

    /** The Arrow field for a column as a case gives it: {"name", "type", "item", "fields"}. */
    static Field field(String name, Map<String, Object> column) {
        String type = (String) column.get("type");
        switch (type) {
            case "list":
                return new Field(name, FieldType.nullable(ArrowType.List.INSTANCE), List.of(field("item", Json.object(column.get("item")))));
            case "object": {
                List<Field> fields = new ArrayList<>();
                for (Object each : Json.list(column.get("fields"))) {
                    fields.add(field((String) Json.object(each).get("name"), Json.object(each)));
                }
                return new Field(name, FieldType.nullable(ArrowType.Struct.INSTANCE), fields);
            }
            case "bool":
                return Field.nullable(name, ArrowType.Bool.INSTANCE);
            case "int":
                return Field.nullable(name, new ArrowType.Int(64, true));
            case "float":
                return Field.nullable(name, new ArrowType.FloatingPoint(FloatingPointPrecision.DOUBLE));
            case "datetime":
                return Field.nullable(name, new ArrowType.Timestamp(TimeUnit.MILLISECOND, "UTC"));
            case "binary":
                return Field.nullable(name, ArrowType.Binary.INSTANCE);
            default:
                return Field.nullable(name, ArrowType.Utf8.INSTANCE); // string; a decimal as its text and a json value as its JSON text
        }
    }

    /** Puts a value, as a case gives it, at a place in a vector. */
    private static void set(FieldVector vector, int index, Map<String, Object> column, Object value) {
        if (value == null) {
            vector.setNull(index);
            if (vector instanceof StructVector struct) { // its fields have a place there too
                List<Object> fields = Json.list(column.get("fields"));
                for (int i = 0; i < fields.size(); i++) {
                    set(struct.getChildrenFromFields().get(i), index, Json.object(fields.get(i)), null);
                }
            }
            return;
        }
        switch ((String) column.get("type")) {
            case "int":
                ((BigIntVector) vector).setSafe(index, Long.parseLong(value.toString()));
                break;
            case "float":
                ((Float8Vector) vector).setSafe(index, value instanceof Number number ? number.doubleValue() : Double.parseDouble((String) value));
                break;
            case "bool":
                ((BitVector) vector).setSafe(index, (Boolean) value ? 1 : 0);
                break;
            case "datetime":
                ((TimeStampMilliTZVector) vector).setSafe(index, OffsetDateTime.parse((String) value).toInstant().toEpochMilli());
                break;
            case "binary":
                ((VarBinaryVector) vector).setSafe(index, Base64.getDecoder().decode((String) value));
                break;
            case "json":
                ((VarCharVector) vector).setSafe(index, Json.write(value).getBytes(StandardCharsets.UTF_8));
                break;
            case "list": {
                ListVector list = (ListVector) vector;
                List<Object> items = Json.list(value);
                int start = list.startNewValue(index);
                for (int i = 0; i < items.size(); i++) {
                    set(list.getDataVector(), start + i, Json.object(column.get("item")), items.get(i));
                }
                list.endValue(index, items.size());
                break;
            }
            case "object": {
                StructVector struct = (StructVector) vector;
                struct.setIndexDefined(index);
                List<Object> fields = Json.list(column.get("fields"));
                for (int i = 0; i < fields.size(); i++) {
                    Map<String, Object> field = Json.object(fields.get(i));
                    set(struct.getChildrenFromFields().get(i), index, field, Json.object(value).get(field.get("name")));
                }
                break;
            }
            default:
                ((VarCharVector) vector).setSafe(index, ((String) value).getBytes(StandardCharsets.UTF_8));
        }
    }

    /** The rows as a whole Arrow IPC stream, a few rows to a batch, with only the columns that some row gives. */
    static byte[] stream(List<Object> columns, List<Object> rows) throws IOException {
        return stream(columns, rows, 3);
    }

    static byte[] stream(List<Object> columns, List<Object> rows, int batch) throws IOException {
        List<Map<String, Object>> given = new ArrayList<>();
        for (Object each : columns) {
            Map<String, Object> column = Json.object(each);
            if (rows.stream().anyMatch(row -> Json.object(row).containsKey(column.get("name")))) {
                given.add(column);
            }
        }
        if (given.isEmpty()) {
            given.add(Json.object(columns.get(0)));
        }
        List<Field> fields = new ArrayList<>();
        for (Map<String, Object> column : given) {
            fields.add(field((String) column.get("name"), column));
        }
        Schema schema = new Schema(fields);
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        try (VectorSchemaRoot all = VectorSchemaRoot.create(schema, ALLOCATOR); VectorSchemaRoot part = VectorSchemaRoot.create(schema, ALLOCATOR);
                ArrowStreamWriter writer = new ArrowStreamWriter(part, null, Channels.newChannel(bytes))) {
            all.allocateNew();
            for (int row = 0; row < rows.size(); row++) {
                for (int i = 0; i < given.size(); i++) {
                    set(all.getVector(i), row, given.get(i), Json.object(rows.get(row)).get(given.get(i).get("name")));
                }
            }
            all.setRowCount(rows.size());
            writer.start();
            for (int start = 0; start < rows.size(); start += batch) {
                try (VectorSchemaRoot slice = all.slice(start, Math.min(batch, rows.size() - start));
                        ArrowRecordBatch record = new VectorUnloader(slice).getRecordBatch()) {
                    new VectorLoader(part).load(record);
                    writer.writeBatch();
                }
            }
            writer.end();
        }
        return bytes.toByteArray();
    }
}
