/* Register the static extensions omitted from the upstream WASI archive.
 * CRuby calls this hook before running the options prelude. */
extern void Init_zlib(void);
extern void Init_digest(void);
extern void Init_md5(void);
extern void Init_sha1(void);
extern void Init_sha2(void);
extern void Init_generator(void);
extern void Init_parser(void);
extern void ruby_init_ext(const char *name, void (*init)(void));

void Init_extra_exts(void)
{
    ruby_init_ext("zlib.so", Init_zlib);
    ruby_init_ext("digest.so", Init_digest);
    ruby_init_ext("digest/md5.so", Init_md5);
    ruby_init_ext("digest/sha1.so", Init_sha1);
    ruby_init_ext("digest/sha2.so", Init_sha2);
    ruby_init_ext("json/ext/generator.so", Init_generator);
    ruby_init_ext("json/ext/parser.so", Init_parser);
}
