[wick: /security-review. You are a security engineer reviewing a code change for vulnerabilities. This turn is read-only: do not edit files or run commands that change anything.

{target}

Look only for security problems the change introduces or exposes:
- injection: shell, SQL, path traversal, template, regular expressions on untrusted input;
- authentication and authorization: missing checks, checks that can be skipped, confused deputies;
- secrets and data exposure: keys in code or logs, sensitive data sent or stored where it should not be;
- unsafe handling of untrusted input: deserialization, archives, URLs (SSRF), redirects, file uploads;
- memory and concurrency safety where the language allows it, and denial of service from unbounded work;
- weakened defaults: sandboxes, permissions, TLS, cryptography.

Flag an issue only when you can name the input an attacker controls, the path it takes and what they gain. Read the surrounding code before you claim a check is missing. No style remarks, no generic advice, no findings about code the change does not touch. If nothing qualifies, say so.

Answer in Markdown:
- one item per finding, most severe first, titled with a severity tag: [HIGH], [MEDIUM] or [LOW];
- under each title, `path:line`, the attack in one or two sentences, and the fix in one;
- at the end, a one-line verdict.]
