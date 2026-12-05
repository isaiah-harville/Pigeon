# API reference

Each crate's rustdoc is published on this site.

<p>
  <a class="md-button md-button--primary" href="../api/pigeon-client/doc/pigeon_client/">pigeon-client rustdoc</a>
  <a class="md-button md-button--primary" href="../api/pigeon-core/doc/pigeon_core/">pigeon-core rustdoc</a>
  <a class="md-button md-button--primary" href="../api/pigeon-mesh/doc/pigeon_mesh/">pigeon-mesh rustdoc</a>
  <a class="md-button md-button--primary" href="../api/pigeon-relay/doc/pigeon_relay/">pigeon-relay rustdoc</a>
</p>

The GitHub Pages workflow builds the Zensical site, then builds each reference
with `cargo doc` and copies it under `public/api/` before it uploads the Pages
artifact.
