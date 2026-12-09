# An exception the script does not rescue: `Table#initialize` refuses a call
# without sizes (`binding::arg_error` -> Ruby's own `ArgumentError`). The guest
# must answer `TAG_RAISE` (6), which means the raise travelled through CRuby's
# Asyncify setjmp/longjmp in the linked libruby.
Table.new
