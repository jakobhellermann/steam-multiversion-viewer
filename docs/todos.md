# TODOs

## Bugs
- Reconnect steam-vent after failure, idle connection, laptop suspend
   - "Also: there's an upstream bug — steam-vent's read-side logs
     `ConnectionReset` but doesn't mark the connection dead, so the writer
     keeps heartbeating into the void until the local socket end closes.
     Worth filing once we're sure."

## View formats
- Unity component-type-specific views (TextComponent)

## Perf
- check for unnecessary requests, caching, profile website and backend
- pptr markers read their whole target: `qualify_pptr` (`dump_value.rs`) does `obj.read()` into a
  `Value` per pptr, without a cache, only for name and class. Silksong 1030303
  7780372375671997910 → 2072692337956276794, `herodynamic_assets_all.bundle`
  `archive:CAB-9f1c78a2da0eba650a6a515589c56380/obj:1140255965157231184` (Hornet's
  `tk2dSpriteAnimation`): node diff took 161 s, its frames point at a few huge
  `tk2dSpriteCollectionData`.
   1. read `struct { m_Name, m_GameObject }` instead of `Value` (rabex `FieldStructDeserializer`)
   2. cache the marker per (file, path id) within one dump
   3. rabex: `FieldStructDeserializer` still walks every remaining field with `IgnoredAny`
      after the last requested one. `from_reader` can't just stop there: `rabex-env/src/streams.rs`
      reads a nested node with it and takes `reader.position()` as the field's end. Either an
      opt-in entry point that stops after the last requested field, or seek over fixed-size
      fields and arrays (`m_ByteSize`, alignment) at any depth.

## Edge casees

- http://localhost:6555/apps/1030300/depots/1030301/manifests/4421626056705534276/diff?path=Hollow+Knight+Silksong_Data%2FStreamingAssets%2Faa%2FStandaloneWindows64%2Fatlases_assets_assets%2Fsprites%2F_atlases%2Fabyss.spriteatlas.bundle&target_depot_id=1030301&target_manifest_id=468692862190470536#archive:CAB-bf54a70ab04d641cdc3c945b2a30ad8d/obj:-7505336056661461232
Diff von file-internen pptrs.
