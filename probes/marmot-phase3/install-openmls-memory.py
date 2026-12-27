"""Keep the scratch memory-storage crate linked to the exact pinned traits."""
import sys
from pathlib import Path

path = Path(sys.argv[1])
pin = sys.argv[2]
assert not Path(".git").exists()
contents = path.read_text().replace('rust-version.workspace = true', 'rust-version = "1.94.0"')
contents = contents.replace('openmls_traits = { workspace = true }',
                            f'openmls_traits = {{ git = "https://github.com/openmls/openmls.git", rev = "{pin}" }}')
contents = contents.replace('thiserror = { workspace = true }', 'thiserror = "2.0"')
contents = contents.replace('serde = { workspace = true, features = ["derive"] }', 'serde = { version = "1.0", features = ["derive"] }')
path.write_text(contents + "\n[workspace]\n")
