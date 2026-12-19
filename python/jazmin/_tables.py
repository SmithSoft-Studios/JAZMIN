"""Tables of other packages (pandas, pyarrow, polars and others that give Arrow data) as Arrow record batches for the
core, which reads the plain Arrow types only: what is another way of holding the same values is cast here first.

Used by the core when it is given such a table in place of rows. Needs pyarrow."""

import sys
from decimal import Decimal

from ._core import JazminValidationError

ROWS = 4096
"""Rows handed to the core at a time: each batch is copied once, so no more than this is held twice."""


def _pyarrow():
    try:
        import pyarrow
    except ImportError:
        raise ImportError(
            "Writing a pandas or Arrow table needs pyarrow, which is not installed: pip install jazmin[arrow]"
        ) from None
    return pyarrow


def _plain(pa, type):
    """The type the core reads for `type`: itself, or the one that holds the same values."""
    t = pa.types
    if t.is_dictionary(type):
        return _plain(pa, type.value_type)
    if t.is_float16(type):
        return pa.float32()
    if t.is_decimal(type) and not t.is_decimal128(type):
        return pa.decimal128(min(type.precision, 38), type.scale)
    if t.is_fixed_size_binary(type):
        return pa.binary()
    if t.is_struct(type):
        return pa.struct([_plain_field(pa, type.field(i)) for i in range(type.num_fields)])
    if t.is_large_list(type):
        return pa.large_list(_plain_field(pa, type.value_field))
    if t.is_list(type) or t.is_fixed_size_list(type):
        return pa.list_(_plain_field(pa, type.value_field))
    # The views are newer than the oldest pyarrow that has the rest.
    if str(type) == "string_view":
        return pa.string()
    if str(type) == "binary_view":
        return pa.binary()
    return type


def _plain_field(pa, field):
    plain = _plain(pa, field.type)
    return field if plain == field.type else field.with_type(plain)


def _has_decimal(pa, type):
    if pa.types.is_struct(type) or pa.types.is_list(type):
        return any(_has_decimal(pa, type.field(i).type) for i in range(type.num_fields))
    return pa.types.is_decimal(type)


class Source:
    """A table to write. `types` is the Arrow schema (its message) its columns have, to take a JAZMIN table's columns
    from. Iterated, it gives a tuple for each part of its rows: a record batch (its message) and a dict of the
    columns whose values are given as Python values instead, which are null in the batch. `schema` is the batches'."""

    def __init__(self, data, targets=None):
        pa = self._pa = _pyarrow()
        self._values = {}
        pandas = sys.modules.get("pandas")
        if pandas is not None and isinstance(data, pandas.DataFrame):
            types, batches = self._of_frame(data, targets or {})
        else:
            try:
                if isinstance(data, pa.RecordBatchReader):
                    batches = data
                elif isinstance(data, pa.Table):
                    batches = data.to_reader()
                elif hasattr(data, "__arrow_c_stream__"):
                    # pyarrow 14 has no reader of another package's stream: it takes the table whole.
                    stream = getattr(pa.RecordBatchReader, "from_stream", None)
                    batches = stream(data) if stream else pa.table(data).to_reader()
                else:
                    batches = [pa.record_batch(data)]
            except (pa.ArrowException, TypeError, ValueError) as error:
                raise TypeError(f"This is not a table, whose rows can be written: {error}") from None
            types = batches.schema if hasattr(batches, "schema") else batches[0].schema
        self._batches = batches
        plain = [_plain_field(pa, field) for field in types]
        self.types = pa.schema(plain).serialize().to_pybytes()
        self._schema = pa.schema(
            [field.with_type(pa.null()) if field.name in self._values else field for field in plain]
        )
        self.schema = self._schema.serialize().to_pybytes()

    def _of_frame(self, frame, targets):
        """A pandas DataFrame, whose missing values are null. The index is written when it has a name."""
        pa = self._pa
        named = [name for name in frame.index.names if name is not None]
        if named:
            frame = frame.reset_index(level=named)
        fields, arrays = [], []
        for at, name in enumerate(frame.columns):
            if not isinstance(name, str):
                raise JazminValidationError(f"A column's name is text, and the DataFrame has {name!r}")
            column = frame.iloc[:, at]
            target = targets.get(name)
            type = array = None
            # A json value is any Python value; a Decimal has its own digits after the point, where an Arrow column
            # has the same for every value: those are written as they are in rows.
            values = target == "json" and "json" not in str(column.dtype)
            if not values and column.dtype == object:
                known = column.notna().to_numpy()
                # Seen from the first value, so that the rest are not made into an array that is not used.
                if known.any() and isinstance(column.iloc[int(known.argmax())], Decimal):
                    values, type = True, pa.decimal128(38)
            if not values:
                try:
                    array = pa.array(column, from_pandas=True)
                except (pa.ArrowException, OverflowError, TypeError, ValueError) as error:
                    if target is None:
                        raise JazminValidationError(
                            f"Column '{name}' has values that have no one type ({error}): give the columns"
                        ) from None
                    values = True
                else:
                    type = array.type
                    values = column.dtype == object and _has_decimal(pa, type)
            fields.append(pa.field(name, type or pa.null()))
            if values:
                self._values[name] = column
                array = pa.nulls(len(frame))
            arrays.append(array)
        schema = pa.schema([pa.field(field.name, array.type) for field, array in zip(fields, arrays)])
        return pa.schema(fields), pa.Table.from_arrays(arrays, schema=schema).to_batches(ROWS)

    def __iter__(self):
        pa = self._pa
        row = 0
        for batch in self._batches:
            for start in range(0, batch.num_rows, ROWS):
                part = batch.slice(start, ROWS)
                arrays = []
                for field, array in zip(self._schema, part.columns):
                    if array.type != field.type:
                        try:
                            if pa.types.is_dictionary(array.type):
                                # Its own values first: pyarrow has no cast of both at once for every type of them.
                                own = array.dictionary.cast(field.type)
                                array = pa.DictionaryArray.from_arrays(array.indices, own)
                            array = array.cast(field.type)
                        except (pa.ArrowException, ValueError) as error:
                            raise JazminValidationError(f"Column '{field.name}': {error}") from None
                    arrays.append(array)
                values = {}
                for name, column in self._values.items():
                    given = column.iloc[row : row + part.num_rows]
                    values[name] = [None if missing else value for value, missing in zip(given.tolist(), given.isna())]
                row += part.num_rows
                yield pa.RecordBatch.from_arrays(arrays, schema=self._schema).serialize().to_pybytes(), values
