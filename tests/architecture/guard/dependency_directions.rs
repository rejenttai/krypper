use super::{
    attribute_is_inspected, derive_is_inspected, expression_is_test_only, ident_name,
    impl_item_attrs, inspected_macro_imports_for_dependency_scan, item_attrs, item_is_test_only,
    macro_is_inspected, module_directory, module_has_path_attribute, path_is_ident, path_label,
    resolve_module, trait_item_attrs, SERDE_PATH_OPTIONS,
};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;
use syn::{Attribute, Item, Meta, Path as RustPath, UseTree, Visibility};

const MAX_CRATE_ROOT_ALIAS_RESOLUTION_PASSES: usize = 64;

#[derive(Clone, Copy)]
pub(super) struct LayerBoundary {
    pub(super) name: &'static str,
    pub(super) root_module: &'static str,
    pub(super) forbidden_root_modules: &'static [&'static str],
    pub(super) inspect_crate_root_aliases: bool,
}

pub(super) const BRAIN_BOUNDARY: LayerBoundary = LayerBoundary {
    name: "Brain",
    root_module: "brain",
    forbidden_root_modules: &["harness", "agent_loop", "streaming"],
    inspect_crate_root_aliases: false,
};

pub(super) const HARNESS_BOUNDARY: LayerBoundary = LayerBoundary {
    name: "Harness",
    root_module: "harness",
    forbidden_root_modules: &["agent_loop"],
    inspect_crate_root_aliases: true,
};

pub(super) fn scan_brain_layer_dependencies(root: &Path) -> Vec<String> {
    scan_layer_dependencies(root, BRAIN_BOUNDARY)
}

pub(super) fn scan_harness_layer_dependencies(root: &Path) -> Vec<String> {
    let crate_root = root.join("src/lib.rs");
    if crate_root.is_file() {
        return scan_harness_layer_from_crate_root(&crate_root);
    }
    scan_layer_dependencies(root, HARNESS_BOUNDARY)
}

fn scan_layer_dependencies(root: &Path, boundary: LayerBoundary) -> Vec<String> {
    let root_file = if root.is_dir() {
        root.join("mod.rs")
    } else {
        root.to_path_buf()
    };
    let root_module_dir = module_directory(&root_file);
    let crate_root = if boundary.inspect_crate_root_aliases {
        root_file
            .parent()
            .and_then(Path::parent)
            .map(|source_directory| source_directory.join("lib.rs"))
    } else {
        None
    };
    scan_layer_dependencies_at(
        &root_file,
        &root_module_dir,
        crate_root.as_deref(),
        boundary,
    )
}

fn scan_harness_layer_from_crate_root(crate_root: &Path) -> Vec<String> {
    let source = match fs::read_to_string(crate_root) {
        Ok(source) => source,
        Err(error) => {
            return vec![format!(
                "{}: unable to read crate root for production Harness dependency scan: {error}",
                crate_root.display()
            )]
        }
    };
    let file = match syn::parse_file(&source) {
        Ok(file) => file,
        Err(_) => {
            return vec![format!(
                "{}: unable to parse crate root for production Harness dependency scan",
                crate_root.display()
            )]
        }
    };
    let harness_modules = file
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Mod(module)
                if ident_name(&module.ident) == "harness" && !item_is_test_only(&module.attrs) =>
            {
                Some(module)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [module] = harness_modules.as_slice() else {
        return vec![format!(
            "{}: unable to locate one production `mod harness` declaration for dependency scan",
            crate_root.display()
        )];
    };
    if module.content.is_some() {
        return vec![format!(
            "{}: unable to inspect inline Harness module from crate root",
            crate_root.display()
        )];
    }
    if module.attrs.iter().any(attribute_has_conditional_path) {
        return vec![format!(
            "{}: unable to inspect conditional Harness module path",
            crate_root.display()
        )];
    }
    let source_directory = crate_root.parent().unwrap_or_else(|| Path::new("."));
    let Some(resolved) = resolve_module(crate_root, source_directory, module, false) else {
        return vec![format!(
            "{}: unable to resolve the production Harness module declared in the crate root",
            crate_root.display()
        )];
    };
    scan_layer_dependencies_at(
        &resolved.file_path,
        &resolved.module_dir,
        Some(crate_root),
        HARNESS_BOUNDARY,
    )
}

fn scan_layer_dependencies_at(
    root_file: &Path,
    root_module_dir: &Path,
    crate_root: Option<&Path>,
    boundary: LayerBoundary,
) -> Vec<String> {
    let mut collection = LayerModuleCollection {
        boundary,
        traversal: LayerModuleTraversal::default(),
        sources: Vec::new(),
        violations: Vec::new(),
        root_module_aliases: HashSet::new(),
    };
    if boundary.inspect_crate_root_aliases {
        if let Some(crate_root) = crate_root {
            collection.root_module_aliases = scan_crate_root_module_aliases(
                crate_root,
                boundary.forbidden_root_modules,
                &mut collection.violations,
            );
        } else {
            collection.violations.push(format!(
                "{}: unable to locate crate root for production {} dependency scan",
                root_file.display(),
                boundary.name
            ));
        }
    }
    collect_layer_module_files(
        root_file,
        root_module_dir,
        false,
        vec![boundary.root_module.to_owned()],
        Vec::new(),
        &mut collection,
    );
    collection
        .sources
        .sort_by(|left, right| left.file_path.cmp(&right.file_path));
    let sources = std::mem::take(&mut collection.sources);
    for source in sources {
        collection.violations.extend(scan_layer_dependency_file(
            &source.file,
            &source.file_path.display().to_string(),
            source.alias_scopes,
            collection.boundary,
            &collection.root_module_aliases,
        ));
    }
    collection.violations.sort();
    collection.violations
}

struct LayerModuleCollection {
    boundary: LayerBoundary,
    traversal: LayerModuleTraversal,
    sources: Vec<LayerSource>,
    violations: Vec<String>,
    root_module_aliases: HashSet<Vec<String>>,
}

fn scan_crate_root_module_aliases(
    crate_root: &Path,
    forbidden_root_modules: &[&str],
    violations: &mut Vec<String>,
) -> HashSet<Vec<String>> {
    let source = match fs::read_to_string(crate_root) {
        Ok(source) => source,
        Err(error) => {
            violations.push(format!(
                "{}: unable to read crate root for module aliases: {error}",
                crate_root.display()
            ));
            return HashSet::new();
        }
    };
    let file = match syn::parse_file(&source) {
        Ok(file) => file,
        Err(_) => {
            violations.push(format!(
                "{}: unable to parse crate root for module aliases",
                crate_root.display()
            ));
            return HashSet::new();
        }
    };

    let mut scan = CrateRootAliasScan {
        visited: HashSet::new(),
        active_files: HashSet::new(),
        aliases: HashSet::new(),
        module_visibility: HashMap::new(),
        relations: HashSet::new(),
        glob_targets: Vec::new(),
        macro_definitions: Vec::new(),
        macro_invocations: Vec::new(),
        violations,
    };
    let module_dir = module_directory(crate_root);
    collect_crate_root_module_aliases(
        &file.items,
        crate_root,
        &module_dir,
        false,
        &mut Vec::new(),
        &HashSet::new(),
        &mut scan,
    );

    let maximum_alias_routes = scan.relations.len().saturating_mul(16).max(64);
    let mut resolved_aliases: HashSet<Vec<String>> = HashSet::new();
    let mut resolved_visible_aliases: HashSet<Vec<String>> = HashSet::new();
    let mut stabilized = false;
    let mut exceeded_route_bound = false;
    for _ in 0..MAX_CRATE_ROOT_ALIAS_RESOLUTION_PASSES {
        let previous_counts = (resolved_aliases.len(), resolved_visible_aliases.len());
        for relation in &scan.relations {
            let binding = &relation.binding;
            let target = &relation.target;
            if target.is_empty() {
                let mut root_routes = forbidden_root_modules
                    .iter()
                    .map(|module| vec![(*module).to_owned()])
                    .collect::<Vec<_>>();
                root_routes.extend(
                    resolved_aliases
                        .iter()
                        .filter(|route| !route.starts_with(binding.as_slice()))
                        .cloned(),
                );
                let projected = root_routes
                    .into_iter()
                    .map(|route| {
                        let mut projected = binding.clone();
                        projected.extend(route);
                        projected
                    })
                    .collect::<Vec<_>>();
                resolved_aliases.extend(projected.iter().cloned());
                if relation.visible_from_harness {
                    let mut visible_root_routes = forbidden_root_modules
                        .iter()
                        .map(|module| vec![(*module).to_owned()])
                        .collect::<Vec<_>>();
                    visible_root_routes.extend(
                        resolved_visible_aliases
                            .iter()
                            .filter(|route| !route.starts_with(binding.as_slice()))
                            .cloned(),
                    );
                    let visible_projected = visible_root_routes
                        .into_iter()
                        .map(|route| {
                            let mut projected = binding.clone();
                            projected.extend(route);
                            projected
                        })
                        .collect::<Vec<_>>();
                    resolved_visible_aliases.extend(visible_projected.iter().cloned());
                    scan.aliases.extend(visible_projected);
                }
            }
            if root_route_is_forbidden(target, forbidden_root_modules, &resolved_aliases) {
                resolved_aliases.insert(binding.clone());
                if relation.visible_from_harness {
                    resolved_visible_aliases.insert(binding.clone());
                    scan.aliases.insert(binding.clone());
                }
            }
            let descendants = resolved_aliases
                .iter()
                .filter(|route| !route.starts_with(binding.as_slice()))
                .filter_map(|route| route.strip_prefix(target.as_slice()))
                .map(|suffix| {
                    let mut route = binding.clone();
                    route.extend_from_slice(suffix);
                    route
                })
                .collect::<Vec<_>>();
            resolved_aliases.extend(descendants.iter().cloned());
            if relation.visible_from_harness {
                let visible_descendants = resolved_visible_aliases
                    .iter()
                    .filter(|route| !route.starts_with(binding.as_slice()))
                    .filter(|route| {
                        module_route_is_visible(route, target.len(), &scan.module_visibility)
                    })
                    .filter_map(|route| route.strip_prefix(target.as_slice()))
                    .map(|suffix| {
                        let mut route = binding.clone();
                        route.extend_from_slice(suffix);
                        route
                    })
                    .collect::<Vec<_>>();
                resolved_visible_aliases.extend(visible_descendants.iter().cloned());
                scan.aliases.extend(visible_descendants);
            }
            if resolved_aliases.len() > maximum_alias_routes {
                exceeded_route_bound = true;
                break;
            }
        }
        if exceeded_route_bound {
            scan.violations.push(format!(
                "{}: crate-root module alias graph exceeded its bounded route count; Harness dependency scan fails closed",
                crate_root.display()
            ));
            break;
        }
        if (resolved_aliases.len(), resolved_visible_aliases.len()) == previous_counts {
            stabilized = true;
            break;
        }
    }
    if !stabilized && !exceeded_route_bound {
        scan.violations.push(format!(
            "{}: crate-root module alias graph did not stabilize; Harness dependency scan fails closed",
            crate_root.display()
        ));
    }

    scan.aliases
        .retain(|route| module_route_is_visible(route, 0, &scan.module_visibility));
    for target in &scan.glob_targets {
        if crate_root_glob_exposes_dependency(
            target,
            forbidden_root_modules,
            &resolved_aliases,
            &resolved_visible_aliases,
            &scan.module_visibility,
        ) {
            scan.violations.push(format!(
                "{}: crate-root module glob re-exports a forbidden production {} dependency",
                crate_root.display(),
                "Harness"
            ));
        }
    }
    let mut protected_macro_names = forbidden_root_modules
        .iter()
        .map(|name| (*name).to_owned())
        .collect::<HashSet<_>>();
    protected_macro_names.extend(scan.aliases.iter().flat_map(|route| route.iter().cloned()));
    let macro_item_keywords = ["mod", "type", "use"]
        .into_iter()
        .map(str::to_owned)
        .collect::<HashSet<_>>();
    let unsafe_macro_definitions = scan
        .macro_definitions
        .iter()
        .filter_map(|(module_path, name, tokens)| {
            (macro_tokens_contain_any_identifier(tokens, &macro_item_keywords)
                || macro_tokens_contain_any_identifier(tokens, &protected_macro_names)
                || macro_tokens_contain_uninspected_invocation(tokens))
            .then_some((module_path.clone(), name.clone()))
        })
        .collect::<HashSet<_>>();
    for (_, name) in &unsafe_macro_definitions {
        scan.violations.push(format!(
            "{}: crate-root macro `{name}` may generate a forbidden Harness dependency and is not expanded",
            crate_root.display()
        ));
    }
    for (origin, module_path, path, tokens) in &scan.macro_invocations {
        let Some(name) = path.last() else {
            continue;
        };
        let matching_definitions = scan
            .macro_definitions
            .iter()
            .filter(|(definition_module, definition, _)| {
                definition == name
                    && macro_definition_scope_matches_invocation(
                        path,
                        module_path,
                        definition_module,
                    )
            })
            .collect::<Vec<_>>();
        if matching_definitions.is_empty()
            || matching_definitions
                .iter()
                .any(|(definition_module, definition, _)| {
                    unsafe_macro_definitions
                        .contains(&(definition_module.clone(), definition.clone()))
                })
            || macro_tokens_contain_any_identifier(tokens, &protected_macro_names)
            || macro_tokens_contain_uninspected_invocation(tokens)
        {
            scan.violations.push(format!(
                "{}: crate-root macro invocation `{name}` may generate a forbidden Harness dependency and is not inspected",
                origin.display()
            ));
        }
    }
    scan.aliases
}

struct CrateRootAliasScan<'a> {
    visited: HashSet<(PathBuf, PathBuf, Vec<String>, Vec<String>)>,
    active_files: HashSet<PathBuf>,
    aliases: HashSet<Vec<String>>,
    module_visibility: HashMap<Vec<String>, bool>,
    relations: HashSet<CrateRootAliasRelation>,
    glob_targets: Vec<Vec<String>>,
    macro_definitions: Vec<(Vec<String>, String, TokenStream)>,
    macro_invocations: Vec<(PathBuf, Vec<String>, Vec<String>, TokenStream)>,
    violations: &'a mut Vec<String>,
}

#[derive(Hash, Eq, PartialEq)]
struct CrateRootAliasRelation {
    binding: Vec<String>,
    target: Vec<String>,
    visible_from_harness: bool,
}

fn macro_tokens_contain_any_identifier(
    tokens: &TokenStream,
    identifiers: &HashSet<String>,
) -> bool {
    tokens.clone().into_iter().any(|token| match token {
        TokenTree::Ident(ident) => identifiers.contains(&ident_name(&ident)),
        TokenTree::Group(group) => {
            macro_tokens_contain_any_identifier(&group.stream(), identifiers)
        }
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

fn macro_tokens_contain_uninspected_invocation(tokens: &TokenStream) -> bool {
    let tokens = tokens.clone().into_iter().collect::<Vec<_>>();
    tokens.iter().enumerate().any(|(index, token)| {
        if let TokenTree::Group(group) = token {
            if macro_tokens_contain_uninspected_invocation(&group.stream()) {
                return true;
            }
        }
        if !matches!(token, TokenTree::Punct(punct) if punct.as_char() == '!')
            || !matches!(tokens.get(index + 1), Some(TokenTree::Group(_)))
            || !matches!(tokens.get(index.wrapping_sub(1)), Some(TokenTree::Ident(_)))
        {
            return false;
        }
        match macro_path_before_bang(&tokens, index) {
            Some(path) => !macro_is_inspected(&path, &HashSet::new()),
            None => token_is_dollar(tokens.get(index.wrapping_sub(2))),
        }
    })
}

fn macro_path_before_bang(tokens: &[TokenTree], bang_index: usize) -> Option<RustPath> {
    let mut start = bang_index.checked_sub(1)?;
    if !matches!(tokens.get(start), Some(TokenTree::Ident(_))) {
        return None;
    }
    loop {
        if start >= 3
            && token_is_colon(tokens.get(start - 2))
            && token_is_colon(tokens.get(start - 1))
            && matches!(tokens.get(start - 3), Some(TokenTree::Ident(_)))
        {
            start -= 3;
        } else if start >= 2
            && token_is_colon(tokens.get(start - 2))
            && token_is_colon(tokens.get(start - 1))
        {
            start -= 2;
            break;
        } else {
            break;
        }
    }
    if start > 0 && token_is_dollar(tokens.get(start - 1)) {
        return None;
    }
    let path_tokens = tokens[start..bang_index].iter().cloned().collect();
    syn::parse2(path_tokens).ok()
}

fn token_is_colon(token: Option<&TokenTree>) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == ':')
}

fn token_is_dollar(token: Option<&TokenTree>) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == '$')
}

fn macro_definition_scope_matches_invocation(
    invocation_path: &[String],
    invocation_module: &[String],
    definition_module: &[String],
) -> bool {
    let Some((_name, prefix)) = invocation_path.split_last() else {
        return false;
    };
    match prefix {
        [] => invocation_module.starts_with(definition_module),
        [root, rest @ ..] if matches!(root.as_str(), "crate" | "$crate") => {
            definition_module == rest
        }
        [self_keyword, rest @ ..] if self_keyword == "self" => {
            let mut resolved = invocation_module.to_vec();
            resolved.extend_from_slice(rest);
            definition_module == resolved
        }
        [first, ..] if first == "super" => {
            let mut resolved = invocation_module.to_vec();
            let mut index = 0;
            while prefix.get(index).is_some_and(|segment| segment == "super") {
                if resolved.pop().is_none() {
                    return false;
                }
                index += 1;
            }
            resolved.extend_from_slice(&prefix[index..]);
            definition_module == resolved
        }
        _ => false,
    }
}

fn collect_crate_root_module_aliases(
    items: &[Item],
    file_path: &Path,
    module_dir: &Path,
    inside_inline_module: bool,
    module_path: &mut Vec<String>,
    inherited_imports: &HashSet<String>,
    scan: &mut CrateRootAliasScan<'_>,
) {
    let mut macro_import_violations = Vec::new();
    let imported_macros = inspected_layer_macro_imports(
        items,
        file_path,
        inherited_imports,
        &mut macro_import_violations,
    );
    scan.violations.extend(macro_import_violations);
    let mut local_imports = LayerImportAliases::default();
    let mut local_type_and_module_names = HashSet::new();
    for item in items {
        if item_is_test_only(item_attrs(item))
            || !item_attributes_are_inspected(item_attrs(item), &imported_macros)
        {
            continue;
        }
        collect_layer_item_aliases(item, &mut local_imports);
        match item {
            Item::Mod(module) => local_type_and_module_names.insert(ident_name(&module.ident)),
            Item::Type(alias) => local_type_and_module_names.insert(ident_name(&alias.ident)),
            _ => false,
        };
    }
    local_type_and_module_names.extend(local_imports.into_keys());
    for item in items {
        if item_is_test_only(item_attrs(item))
            || !item_attributes_are_inspected(item_attrs(item), &imported_macros)
        {
            continue;
        }
        if let Item::Use(item_use) = item {
            // In Rust 2021, an explicit leading `::` selects the extern prelude.
            if item_use.leading_colon.is_some() {
                continue;
            }
            collect_crate_root_use_aliases(
                &item_use.tree,
                &mut Vec::new(),
                module_path,
                &local_type_and_module_names,
                crate_root_alias_is_visible_from_harness(&item_use.vis, module_path),
                scan,
            );
        }
    }
    for item in items {
        if item_is_test_only(item_attrs(item)) {
            continue;
        }
        if !item_attributes_are_inspected(item_attrs(item), &imported_macros) {
            scan.violations.push(format!(
                "{}: uninspected crate-root item attribute may affect Harness dependency aliases",
                file_path.display()
            ));
            if matches!(item, Item::Mod(_) | Item::Use(_) | Item::Type(_)) {
                continue;
            }
        }
        match item {
            Item::Use(_) => {}
            Item::Type(item_type) => {
                let mut collector = CrateRootTypePathCollector::default();
                collector.visit_type(&item_type.ty);
                let binding = ident_name(&item_type.ident);
                for target in collector.paths {
                    let target = resolve_crate_root_local_target(
                        &target,
                        module_path,
                        &local_type_and_module_names,
                    )
                    .unwrap_or(target);
                    add_crate_root_alias_target_relation(
                        target,
                        &binding,
                        module_path,
                        crate_root_alias_is_visible_from_harness(&item_type.vis, module_path),
                        scan,
                    );
                }
            }
            Item::Mod(module) => {
                let has_conditional_path = module.attrs.iter().any(attribute_has_conditional_path);
                let has_unresolved_inline_path =
                    module.content.is_some() && module_has_path_attribute(&module.attrs);
                if has_conditional_path || has_unresolved_inline_path {
                    let path_kind = if has_conditional_path {
                        "conditional path"
                    } else {
                        "inline path"
                    };
                    scan.violations.push(format!(
                        "{}: unable to inspect {path_kind} for crate-root production module `{}`",
                        file_path.display(),
                        module.ident
                    ));
                    continue;
                }
                let visible = crate_root_alias_is_visible_from_harness(&module.vis, module_path);
                module_path.push(ident_name(&module.ident));
                scan.module_visibility
                    .entry(module_path.clone())
                    .and_modify(|previous| *previous |= visible)
                    .or_insert(visible);
                if let Some((_, nested)) = &module.content {
                    let nested_dir = module_dir.join(ident_name(&module.ident));
                    collect_crate_root_module_aliases(
                        nested,
                        file_path,
                        &nested_dir,
                        true,
                        module_path,
                        &imported_macros,
                        scan,
                    );
                } else if let Some(resolved) =
                    resolve_module(file_path, module_dir, module, inside_inline_module)
                {
                    collect_crate_root_module_file_aliases(
                        &resolved.file_path,
                        &resolved.module_dir,
                        module_path,
                        &imported_macros,
                        scan,
                    );
                } else {
                    scan.violations.push(format!(
                        "{}: unable to resolve crate-root production module `{}` for Harness dependency scan",
                        file_path.display(),
                        module.ident
                    ));
                }
                module_path.pop();
            }
            Item::Macro(item_macro) => {
                if let Some(name) = &item_macro.ident {
                    scan.macro_definitions.push((
                        module_path.clone(),
                        ident_name(name),
                        item_macro.mac.tokens.clone(),
                    ));
                } else if !item_macro.mac.path.segments.is_empty() {
                    scan.macro_invocations.push((
                        file_path.to_path_buf(),
                        module_path.clone(),
                        item_macro
                            .mac
                            .path
                            .segments
                            .iter()
                            .map(|segment| ident_name(&segment.ident))
                            .collect(),
                        item_macro.mac.tokens.clone(),
                    ));
                } else {
                    scan.violations.push(format!(
                        "{}: crate-root macro invocation has no inspectable path",
                        file_path.display()
                    ));
                }
            }
            Item::ExternCrate(item_extern) => {
                if ident_name(&item_extern.ident) == "self" {
                    let binding = item_extern
                        .rename
                        .as_ref()
                        .map(|(_, ident)| ident_name(ident))
                        .unwrap_or_else(|| ident_name(&item_extern.ident));
                    add_crate_root_self_alias_relation(
                        &binding,
                        module_path,
                        crate_root_alias_is_visible_from_harness(&item_extern.vis, module_path),
                        scan,
                    );
                }
            }
            Item::Verbatim(_) => scan.violations.push(format!(
                "{}: uninspected crate-root Rust syntax may affect Harness dependency aliases",
                file_path.display()
            )),
            _ => {}
        }
    }
}

#[derive(Default)]
struct CrateRootTypePathCollector {
    paths: Vec<Vec<String>>,
}

impl Visit<'_> for CrateRootTypePathCollector {
    fn visit_path(&mut self, path: &RustPath) {
        if path.leading_colon.is_none() {
            self.paths.push(
                path.segments
                    .iter()
                    .map(|segment| ident_name(&segment.ident))
                    .collect(),
            );
        }
        syn::visit::visit_path(self, path);
    }
}

fn item_attributes_are_inspected(
    attributes: &[Attribute],
    imported_macros: &HashSet<String>,
) -> bool {
    attributes.iter().all(|attribute| {
        if associated_builtin_meta_is_inspected(&attribute.meta)
            || attribute_is_inspected(attribute, imported_macros, 0, &HashSet::new())
        {
            return true;
        }
        if attribute.path().segments.len() != 1 {
            return false;
        }
        let name = path_label(attribute.path());
        match name.as_str() {
            "allow" | "cfg" | "deprecated" | "deny" | "doc" | "expect" | "forbid" | "path"
            | "warn" => true,
            "cfg_attr" => {
                let Meta::List(list) = &attribute.meta else {
                    return false;
                };
                let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
                syn::parse::Parser::parse2(parser, list.tokens.clone()).is_ok_and(|items| {
                    items
                        .iter()
                        .skip(1)
                        .all(|meta| item_meta_is_inspected(meta, imported_macros))
                })
            }
            _ => false,
        }
    })
}

fn inspected_layer_macro_imports(
    items: &[Item],
    file_path: &Path,
    inherited_imports: &HashSet<String>,
    violations: &mut Vec<String>,
) -> HashSet<String> {
    let mut import_violations = Vec::new();
    let mut imported =
        inspected_macro_imports_for_dependency_scan(items, file_path, &mut import_violations);
    violations.extend(import_violations);
    if items.iter().any(item_imports_super_glob) {
        imported.extend(inherited_imports.iter().cloned());
    }
    imported
}

fn item_imports_super_glob(item: &Item) -> bool {
    let Item::Use(item_use) = item else {
        return false;
    };
    fn use_tree_imports_super_glob(tree: &UseTree, prefix: &mut Vec<String>) -> bool {
        match tree {
            UseTree::Path(path) => {
                prefix.push(ident_name(&path.ident));
                let found = use_tree_imports_super_glob(&path.tree, prefix);
                prefix.pop();
                found
            }
            UseTree::Group(group) => group
                .items
                .iter()
                .any(|tree| use_tree_imports_super_glob(tree, prefix)),
            UseTree::Glob(_) => prefix.as_slice() == ["super"],
            UseTree::Name(_) | UseTree::Rename(_) => false,
        }
    }
    use_tree_imports_super_glob(&item_use.tree, &mut Vec::new())
}

fn associated_builtin_meta_is_inspected(meta: &Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("inline") || path.is_ident("must_use"),
        Meta::List(list) if list.path.is_ident("inline") => list
            .parse_args::<syn::Ident>()
            .is_ok_and(|level| matches!(level.to_string().as_str(), "always" | "never")),
        Meta::NameValue(value) if value.path.is_ident("must_use") => matches!(
            &value.value,
            syn::Expr::Lit(expression) if matches!(expression.lit, syn::Lit::Str(_))
        ),
        _ => false,
    }
}

fn item_meta_is_inspected(meta: &Meta, imported_macros: &HashSet<String>) -> bool {
    if associated_builtin_meta_is_inspected(meta) {
        return true;
    }
    match meta {
        Meta::Path(path) => [
            "allow",
            "cfg",
            "deprecated",
            "deny",
            "doc",
            "expect",
            "forbid",
            "warn",
        ]
        .iter()
        .any(|name| path.is_ident(name)),
        Meta::NameValue(value) => value.path.is_ident("deprecated") || value.path.is_ident("doc"),
        Meta::List(list) => {
            if list.path.segments.len() != 1 {
                return false;
            }
            let name = ident_name(&list.path.segments[0].ident);
            if name == "cfg_attr" {
                let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
                return syn::parse::Parser::parse2(parser, list.tokens.clone()).is_ok_and(
                    |items| {
                        items
                            .iter()
                            .skip(1)
                            .all(|meta| item_meta_is_inspected(meta, imported_macros))
                    },
                );
            }
            if name == "derive" {
                let parser =
                    syn::punctuated::Punctuated::<RustPath, syn::Token![,]>::parse_terminated;
                return syn::parse::Parser::parse2(parser, list.tokens.clone()).is_ok_and(
                    |derives| {
                        derives
                            .iter()
                            .all(|derive| derive_is_inspected(derive, imported_macros))
                    },
                );
            }
            matches!(
                name.as_str(),
                "allow"
                    | "cfg"
                    | "deprecated"
                    | "deny"
                    | "doc"
                    | "expect"
                    | "forbid"
                    | "ignore"
                    | "link"
                    | "non_exhaustive"
                    | "serde"
                    | "test"
                    | "warn"
            )
        }
    }
}

fn module_route_is_visible(
    route: &[String],
    visible_prefix_len: usize,
    module_visibility: &HashMap<Vec<String>, bool>,
) -> bool {
    ((visible_prefix_len + 1)..=route.len())
        .all(|depth| module_visibility.get(&route[..depth]) != Some(&false))
}

fn crate_root_alias_is_visible_from_harness(
    visibility: &Visibility,
    module_path: &[String],
) -> bool {
    if module_path.is_empty() {
        return true;
    }
    match visibility {
        Visibility::Public(_) => true,
        Visibility::Restricted(restricted) => {
            let Some(scope) = normalize_crate_root_path(
                &restricted
                    .path
                    .segments
                    .iter()
                    .map(|segment| ident_name(&segment.ident))
                    .collect::<Vec<_>>(),
                module_path,
            ) else {
                return false;
            };
            scope.is_empty() || (scope.len() == 1 && scope[0] == "harness")
        }
        Visibility::Inherited => false,
    }
}

fn collect_crate_root_module_file_aliases(
    file_path: &Path,
    module_dir: &Path,
    module_path: &mut Vec<String>,
    inherited_imports: &HashSet<String>,
    scan: &mut CrateRootAliasScan<'_>,
) {
    let normalized_file = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    if scan.active_files.contains(&normalized_file) {
        scan.violations.push(format!(
            "{}: recursive crate-root module source is not inspected for Harness dependencies",
            file_path.display()
        ));
        return;
    }
    let normalized_module_dir = module_dir
        .canonicalize()
        .unwrap_or_else(|_| module_dir.to_path_buf());
    let mut inherited_import_key = inherited_imports.iter().cloned().collect::<Vec<_>>();
    inherited_import_key.sort();
    if !scan.visited.insert((
        normalized_file.clone(),
        normalized_module_dir,
        module_path.clone(),
        inherited_import_key,
    )) {
        return;
    }
    let source = match fs::read_to_string(file_path) {
        Ok(source) => source,
        Err(error) => {
            scan.violations.push(format!(
                "{}: unable to read crate-root production module for Harness dependency scan: {error}",
                file_path.display()
            ));
            return;
        }
    };
    let file = match syn::parse_file(&source) {
        Ok(file) => file,
        Err(_) => {
            scan.violations.push(format!(
                "{}: unable to parse crate-root production module for Harness dependency scan",
                file_path.display()
            ));
            return;
        }
    };
    scan.active_files.insert(normalized_file.clone());
    collect_crate_root_module_aliases(
        &file.items,
        file_path,
        module_dir,
        false,
        module_path,
        inherited_imports,
        scan,
    );
    scan.active_files.remove(&normalized_file);
}

fn collect_crate_root_use_aliases(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    module_path: &[String],
    local_names: &HashSet<String>,
    visible_from_harness: bool,
    scan: &mut CrateRootAliasScan<'_>,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(ident_name(&path.ident));
            collect_crate_root_use_aliases(
                &path.tree,
                prefix,
                module_path,
                local_names,
                visible_from_harness,
                scan,
            );
            prefix.pop();
        }
        UseTree::Name(name) => {
            let binding = ident_name(&name.ident);
            if binding == "self" {
                if let Some(binding) = prefix.last() {
                    add_crate_root_alias_relation(
                        prefix,
                        binding,
                        module_path,
                        local_names,
                        visible_from_harness,
                        scan,
                    );
                } else {
                    scan.violations.push(
                        "crate-root self re-export has no source path; Harness dependency scan fails closed"
                            .to_owned(),
                    );
                }
            } else {
                prefix.push(binding.clone());
                add_crate_root_alias_relation(
                    prefix,
                    &binding,
                    module_path,
                    local_names,
                    visible_from_harness,
                    scan,
                );
                prefix.pop();
            }
        }
        UseTree::Rename(rename) => {
            prefix.push(ident_name(&rename.ident));
            let source = if ident_name(&rename.ident) == "self" {
                &prefix[..prefix.len() - 1]
            } else {
                prefix.as_slice()
            };
            add_crate_root_alias_relation(
                source,
                &ident_name(&rename.rename),
                module_path,
                local_names,
                visible_from_harness,
                scan,
            );
            prefix.pop();
        }
        UseTree::Group(group) => {
            for item in &group.items {
                collect_crate_root_use_aliases(
                    item,
                    prefix,
                    module_path,
                    local_names,
                    visible_from_harness,
                    scan,
                );
            }
        }
        UseTree::Glob(_) => {
            if let Some(target) = resolve_crate_root_local_target(prefix, module_path, local_names)
            {
                scan.glob_targets.push(target);
            }
        }
    }
}

fn add_crate_root_alias_relation(
    source: &[String],
    binding: &str,
    module_path: &[String],
    local_names: &HashSet<String>,
    visible_from_harness: bool,
    scan: &mut CrateRootAliasScan<'_>,
) {
    // A use cannot resolve through the very binding it introduces.
    let target = if source.first().is_some_and(|first| first == binding) {
        normalize_crate_root_path(source, module_path)
    } else {
        resolve_crate_root_local_target(source, module_path, local_names)
    };
    let Some(target) = target else {
        return;
    };
    add_crate_root_alias_target_relation(target, binding, module_path, visible_from_harness, scan);
}

fn add_crate_root_alias_target_relation(
    target: Vec<String>,
    binding: &str,
    module_path: &[String],
    visible_from_harness: bool,
    scan: &mut CrateRootAliasScan<'_>,
) {
    let mut alias = module_path.to_vec();
    alias.push(binding.to_owned());
    scan.relations.insert(CrateRootAliasRelation {
        binding: alias,
        target,
        visible_from_harness,
    });
}

fn add_crate_root_self_alias_relation(
    binding: &str,
    module_path: &[String],
    visible_from_harness: bool,
    scan: &mut CrateRootAliasScan<'_>,
) {
    let mut alias = module_path.to_vec();
    alias.push(binding.to_owned());
    scan.relations.insert(CrateRootAliasRelation {
        binding: alias,
        target: Vec::new(),
        visible_from_harness,
    });
}

fn resolve_crate_root_local_target(
    path: &[String],
    module_path: &[String],
    local_names: &HashSet<String>,
) -> Option<Vec<String>> {
    if path.first().is_some_and(|first| {
        !matches!(first.as_str(), "crate" | "$crate" | "self" | "super")
            && local_names.contains(first)
    }) {
        let mut target = module_path.to_vec();
        target.extend_from_slice(path);
        Some(target)
    } else {
        normalize_crate_root_path(path, module_path)
    }
}

fn normalize_crate_root_path(path: &[String], module_path: &[String]) -> Option<Vec<String>> {
    match path.first().map(String::as_str) {
        Some("crate" | "$crate") => Some(path[1..].to_vec()),
        Some("self") => {
            let mut absolute = module_path.to_vec();
            absolute.extend_from_slice(&path[1..]);
            Some(absolute)
        }
        Some("super") => {
            let mut absolute = module_path.to_vec();
            let mut index = 0;
            while path.get(index).is_some_and(|segment| segment == "super") {
                absolute.pop()?;
                index += 1;
            }
            absolute.extend_from_slice(&path[index..]);
            Some(absolute)
        }
        Some(_) => Some(path.to_vec()),
        None => None,
    }
}

fn crate_root_glob_exposes_dependency(
    target: &[String],
    forbidden_root_modules: &[&str],
    internal_aliases: &HashSet<Vec<String>>,
    exposed_members: &HashSet<Vec<String>>,
    module_visibility: &HashMap<Vec<String>, bool>,
) -> bool {
    // A glob resolves its target inside the declaring module. An internal alias
    // can name that target without making the alias itself visible to Harness.
    target.is_empty()
        || root_route_is_forbidden(target, forbidden_root_modules, internal_aliases)
        || exposed_members.iter().any(|alias| {
            alias.starts_with(target)
                && module_route_is_visible(alias, target.len(), module_visibility)
        })
}

fn root_route_is_forbidden(
    route: &[String],
    forbidden_root_modules: &[&str],
    aliases: &HashSet<Vec<String>>,
) -> bool {
    forbidden_root_modules
        .iter()
        .any(|module| route.first().is_some_and(|segment| segment == module))
        || aliases
            .iter()
            .any(|alias| route.starts_with(alias.as_slice()))
}

fn root_path_is_forbidden_module(
    path: &[String],
    forbidden_root_modules: &[&str],
    aliases: &HashSet<Vec<String>>,
) -> bool {
    let route = match path {
        [root, rest @ ..] if matches!(root.as_str(), "crate" | "$crate") => rest,
        _ => path,
    };
    root_route_is_forbidden(route, forbidden_root_modules, aliases)
}

fn collect_layer_module_files(
    file_path: &Path,
    module_dir: &Path,
    inside_inline_module: bool,
    module_path: Vec<String>,
    parent_alias_scopes: LayerAliasScopes,
    collection: &mut LayerModuleCollection,
) {
    let normalized_file = file_path
        .canonicalize()
        .unwrap_or_else(|_| file_path.to_path_buf());
    let normalized_module_dir = module_dir
        .canonicalize()
        .unwrap_or_else(|_| module_dir.to_path_buf());
    let visit_key = LayerModuleVisitKey {
        file_path: normalized_file.clone(),
        module_dir: normalized_module_dir,
        inside_inline_module,
        module_path: module_path.clone(),
        parent_alias_scopes: layer_alias_scopes_key(&parent_alias_scopes),
    };
    match collection.traversal.enter(visit_key) {
        Ok(true) => {}
        Ok(false) => return,
        Err(()) => {
            collection.violations.push(format!(
                "{}: recursive production {} module source is not inspected for dependencies",
                file_path.display(),
                collection.boundary.name
            ));
            return;
        }
    }
    collect_layer_module_file_contents(
        file_path,
        module_dir,
        inside_inline_module,
        module_path,
        parent_alias_scopes,
        collection,
    );
    collection.traversal.active_files.remove(&normalized_file);
}

fn collect_layer_module_file_contents(
    file_path: &Path,
    module_dir: &Path,
    inside_inline_module: bool,
    module_path: Vec<String>,
    parent_alias_scopes: LayerAliasScopes,
    collection: &mut LayerModuleCollection,
) {
    let source = match fs::read_to_string(file_path) {
        Ok(source) => source,
        Err(error) => {
            collection.violations.push(format!(
                "{}: unable to read production {} source: {error}",
                file_path.display(),
                collection.boundary.name
            ));
            return;
        }
    };
    let file = match syn::parse_file(&source) {
        Ok(file) => file,
        Err(_) => {
            collection.violations.push(format!(
                "{}: unable to parse {} Rust source",
                file_path.display(),
                collection.boundary.name
            ));
            return;
        }
    };
    let mut alias_scopes = parent_alias_scopes;
    alias_scopes.push(LayerAliasScope::module(
        layer_import_aliases(&file.items, &module_path),
        module_path.clone(),
    ));
    collection.sources.push(LayerSource {
        file_path: file_path.to_path_buf(),
        file: file.clone(),
        alias_scopes: alias_scopes.clone(),
    });
    collect_layer_module_items(
        &file.items,
        &LayerModuleContext {
            file_path,
            module_dir,
            inside_inline_module,
            module_path,
        },
        &alias_scopes,
        collection,
    );
}

fn collect_layer_module_items(
    items: &[Item],
    context: &LayerModuleContext<'_>,
    alias_scopes: &LayerAliasScopes,
    collection: &mut LayerModuleCollection,
) {
    for item in items {
        if item_is_test_only(item_attrs(item)) {
            continue;
        }
        let Item::Mod(module) = item else {
            continue;
        };
        let has_conditional_path = module.attrs.iter().any(attribute_has_conditional_path);
        let has_unresolved_inline_path =
            module.content.is_some() && module_has_path_attribute(&module.attrs);
        if has_conditional_path || has_unresolved_inline_path {
            let path_kind = if has_conditional_path {
                "conditional path"
            } else {
                "inline path"
            };
            collection.violations.push(format!(
                "{}: unable to inspect {path_kind} for production {} module `{}`",
                context.file_path.display(),
                collection.boundary.name,
                module.ident
            ));
            continue;
        }
        if let Some((_, nested)) = &module.content {
            let nested_dir = context.module_dir.join(ident_name(&module.ident));
            let mut nested_module_path = context.module_path.clone();
            nested_module_path.push(ident_name(&module.ident));
            let mut nested_alias_scopes = alias_scopes.clone();
            nested_alias_scopes.push(LayerAliasScope::module(
                layer_import_aliases(nested, &nested_module_path),
                nested_module_path.clone(),
            ));
            collect_layer_module_items(
                nested,
                &LayerModuleContext {
                    file_path: context.file_path,
                    module_dir: &nested_dir,
                    inside_inline_module: true,
                    module_path: nested_module_path,
                },
                &nested_alias_scopes,
                collection,
            );
        } else if let Some(resolved) = resolve_module(
            context.file_path,
            context.module_dir,
            module,
            context.inside_inline_module,
        ) {
            let mut nested_module_path = context.module_path.clone();
            nested_module_path.push(ident_name(&module.ident));
            collect_layer_module_files(
                &resolved.file_path,
                &resolved.module_dir,
                false,
                nested_module_path,
                alias_scopes.clone(),
                collection,
            );
        } else {
            collection.violations.push(format!(
                "{}: unable to resolve production {} module `{}`",
                context.file_path.display(),
                collection.boundary.name,
                module.ident
            ));
        }
    }
}

fn attribute_has_conditional_path(attribute: &Attribute) -> bool {
    if !path_is_ident(attribute.path(), "cfg_attr") {
        return false;
    }
    let Meta::List(list) = &attribute.meta else {
        return true;
    };
    let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
    let Ok(items) = syn::parse::Parser::parse2(parser, list.tokens.clone()) else {
        return true;
    };
    items.iter().skip(1).any(meta_declares_path_attribute)
}

fn meta_declares_path_attribute(meta: &Meta) -> bool {
    match meta {
        Meta::NameValue(value) => path_is_ident(&value.path, "path"),
        Meta::List(list) if path_is_ident(&list.path, "cfg_attr") => {
            let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
            syn::parse::Parser::parse2(parser, list.tokens.clone())
                .map(|items| items.iter().skip(1).any(meta_declares_path_attribute))
                .unwrap_or(true)
        }
        Meta::Path(_) | Meta::List(_) => false,
    }
}

struct LayerModuleContext<'a> {
    file_path: &'a Path,
    module_dir: &'a Path,
    inside_inline_module: bool,
    module_path: Vec<String>,
}

type LayerImportAliases = std::collections::HashMap<String, Vec<Vec<String>>>;
type LayerAliasScopes = Vec<LayerAliasScope>;

#[derive(Clone)]
struct LayerAliasScope {
    aliases: LayerImportAliases,
    is_module: bool,
    module_path: Option<Vec<String>>,
}

impl LayerAliasScope {
    fn module(aliases: LayerImportAliases, module_path: Vec<String>) -> Self {
        Self {
            aliases,
            is_module: true,
            module_path: Some(module_path),
        }
    }

    fn block(aliases: LayerImportAliases) -> Self {
        Self {
            aliases,
            is_module: false,
            module_path: None,
        }
    }
}

#[derive(Hash, Eq, PartialEq)]
struct LayerAliasScopeKey {
    is_module: bool,
    module_path: Option<Vec<String>>,
    aliases: Vec<(String, Vec<Vec<String>>)>,
}

#[derive(Hash, Eq, PartialEq)]
struct LayerModuleVisitKey {
    file_path: PathBuf,
    module_dir: PathBuf,
    inside_inline_module: bool,
    module_path: Vec<String>,
    parent_alias_scopes: Vec<LayerAliasScopeKey>,
}

#[derive(Default)]
struct LayerModuleTraversal {
    active_files: HashSet<PathBuf>,
    visited: HashSet<LayerModuleVisitKey>,
}

impl LayerModuleTraversal {
    fn enter(&mut self, key: LayerModuleVisitKey) -> Result<bool, ()> {
        if self.active_files.contains(&key.file_path) {
            return Err(());
        }
        if self.visited.contains(&key) {
            return Ok(false);
        }
        self.active_files.insert(key.file_path.clone());
        self.visited.insert(key);
        Ok(true)
    }
}

fn layer_alias_scopes_key(scopes: &LayerAliasScopes) -> Vec<LayerAliasScopeKey> {
    scopes
        .iter()
        .map(|scope| {
            let mut aliases = scope
                .aliases
                .iter()
                .map(|(name, targets)| {
                    let mut targets = targets.clone();
                    targets.sort();
                    (name.clone(), targets)
                })
                .collect::<Vec<_>>();
            aliases.sort_by(|left, right| left.0.cmp(&right.0));
            LayerAliasScopeKey {
                is_module: scope.is_module,
                module_path: scope.module_path.clone(),
                aliases,
            }
        })
        .collect()
}

struct LayerSource {
    file_path: PathBuf,
    file: syn::File,
    alias_scopes: LayerAliasScopes,
}

pub(super) fn scan_brain_layer_source(source: &str, origin: &str) -> Vec<String> {
    scan_layer_source(source, origin, BRAIN_BOUNDARY)
}

pub(super) fn scan_harness_layer_source(source: &str, origin: &str) -> Vec<String> {
    scan_layer_source(source, origin, HARNESS_BOUNDARY)
}

fn scan_layer_source(source: &str, origin: &str, boundary: LayerBoundary) -> Vec<String> {
    let Ok(file) = syn::parse_file(source) else {
        return vec![format!(
            "{origin}: unable to parse {} Rust source",
            boundary.name
        )];
    };
    let module_path = vec![boundary.root_module.to_owned()];
    let aliases = vec![LayerAliasScope::module(
        layer_import_aliases(&file.items, &module_path),
        module_path,
    )];
    scan_layer_dependency_file(&file, origin, aliases, boundary, &HashSet::new())
}

fn scan_layer_dependency_file(
    file: &syn::File,
    origin: &str,
    alias_scopes: LayerAliasScopes,
    boundary: LayerBoundary,
    root_module_aliases: &HashSet<Vec<String>>,
) -> Vec<String> {
    let mut violations = Vec::new();
    let imported_macros = if boundary.inspect_crate_root_aliases {
        inspected_layer_macro_imports(
            &file.items,
            Path::new(origin),
            &HashSet::new(),
            &mut violations,
        )
    } else {
        HashSet::new()
    };
    let mut visitor = LayerDependencyVisitor {
        origin: origin.to_owned(),
        alias_scopes,
        boundary,
        root_module_aliases,
        inspected_macro_scopes: vec![imported_macros],
        block_depth: 0,
        violations,
    };
    visitor.visit_file(file);
    visitor.violations
}

struct LayerDependencyVisitor<'a> {
    origin: String,
    alias_scopes: LayerAliasScopes,
    boundary: LayerBoundary,
    root_module_aliases: &'a HashSet<Vec<String>>,
    inspected_macro_scopes: Vec<HashSet<String>>,
    block_depth: usize,
    violations: Vec<String>,
}

fn serde_attribute_contains_forbidden_dependency(
    attribute: &Attribute,
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    fn meta_contains_forbidden_dependency(
        meta: &Meta,
        alias_scopes: &LayerAliasScopes,
        forbidden_root_modules: &[&str],
        root_module_aliases: &HashSet<Vec<String>>,
    ) -> bool {
        match meta {
            Meta::Path(_) => false,
            Meta::NameValue(value) => {
                let option = path_label(&value.path);
                if !SERDE_PATH_OPTIONS.contains(&option.as_str()) && option != "bound" {
                    return false;
                }
                match &value.value {
                    syn::Expr::Lit(expression) => match &expression.lit {
                        syn::Lit::Str(string) => serde_path_string_contains_forbidden_dependency(
                            &string.value(),
                            alias_scopes,
                            forbidden_root_modules,
                            root_module_aliases,
                        ),
                        _ => false,
                    },
                    expression => {
                        let mut probe = LayerPathDependencyProbe {
                            alias_scopes,
                            forbidden_root_modules,
                            root_module_aliases,
                            found: false,
                        };
                        probe.visit_expr(expression);
                        probe.found
                    }
                }
            }
            Meta::List(list) => {
                let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
                let Ok(items) = syn::parse::Parser::parse2(parser, list.tokens.clone()) else {
                    return true;
                };
                if path_is_ident(&list.path, "cfg_attr") {
                    if items.first().is_some_and(super::cfg_is_test_only) {
                        return false;
                    }
                    items.iter().skip(1).any(|item| {
                        meta_contains_forbidden_dependency(
                            item,
                            alias_scopes,
                            forbidden_root_modules,
                            root_module_aliases,
                        )
                    })
                } else {
                    items.iter().any(|item| {
                        meta_contains_forbidden_dependency(
                            item,
                            alias_scopes,
                            forbidden_root_modules,
                            root_module_aliases,
                        )
                    })
                }
            }
        }
    }

    match &attribute.meta {
        Meta::List(list) if path_is_ident(&list.path, "serde") => {
            let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
            let Ok(items) = attribute.parse_args_with(parser) else {
                return true;
            };
            items.iter().any(|item| {
                meta_contains_forbidden_dependency(
                    item,
                    alias_scopes,
                    forbidden_root_modules,
                    root_module_aliases,
                )
            })
        }
        Meta::List(list) if path_is_ident(&list.path, "cfg_attr") => {
            meta_contains_forbidden_dependency(
                &attribute.meta,
                alias_scopes,
                forbidden_root_modules,
                root_module_aliases,
            )
        }
        _ => false,
    }
}

fn serde_path_string_contains_forbidden_dependency(
    value: &str,
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    let mut probe = LayerPathDependencyProbe {
        alias_scopes,
        forbidden_root_modules,
        root_module_aliases,
        found: false,
    };
    if let Ok(path) = syn::parse_str::<RustPath>(value) {
        probe.visit_path(&path);
        return probe.found;
    }
    if let Ok(ty) = syn::parse_str::<syn::Type>(value) {
        probe.visit_type(&ty);
        return probe.found;
    }
    let parser =
        syn::punctuated::Punctuated::<syn::WherePredicate, syn::Token![,]>::parse_terminated;
    if let Ok(predicates) = syn::parse::Parser::parse_str(parser, value) {
        for predicate in &predicates {
            probe.visit_where_predicate(predicate);
        }
        return probe.found;
    }
    true
}

struct LayerPathDependencyProbe<'a> {
    alias_scopes: &'a LayerAliasScopes,
    forbidden_root_modules: &'a [&'a str],
    root_module_aliases: &'a HashSet<Vec<String>>,
    found: bool,
}

impl Visit<'_> for LayerPathDependencyProbe<'_> {
    fn visit_path(&mut self, path: &RustPath) {
        let segments = path
            .segments
            .iter()
            .map(|segment| ident_name(&segment.ident))
            .collect::<Vec<_>>();
        self.found |= path_resolves_to_forbidden_dependency(
            &segments,
            self.alias_scopes,
            self.forbidden_root_modules,
            self.root_module_aliases,
        );
        syn::visit::visit_path(self, path);
    }
}

impl Visit<'_> for LayerDependencyVisitor<'_> {
    fn visit_item(&mut self, item: &Item) {
        if item_is_test_only(item_attrs(item)) {
            return;
        }
        self.inspect_item_attributes(item_attrs(item));
        syn::visit::visit_item(self, item);
    }

    fn visit_item_use(&mut self, item: &syn::ItemUse) {
        inspect_layer_use_tree(
            &item.tree,
            &mut Vec::new(),
            &self.origin,
            &self.alias_scopes,
            &mut self.violations,
            self.boundary,
            self.root_module_aliases,
        );
    }

    fn visit_path(&mut self, path: &RustPath) {
        let segments = path
            .segments
            .iter()
            .map(|segment| ident_name(&segment.ident))
            .collect::<Vec<_>>();
        if path_resolves_to_forbidden_dependency(
            &segments,
            &self.alias_scopes,
            self.boundary.forbidden_root_modules,
            self.root_module_aliases,
        ) {
            self.violations.push(format!(
                "{}: production {} path imports a forbidden application module",
                self.origin, self.boundary.name,
            ));
        }
        syn::visit::visit_path(self, path);
    }

    fn visit_attribute(&mut self, attribute: &Attribute) {
        if self.boundary.inspect_crate_root_aliases
            && serde_attribute_contains_forbidden_dependency(
                attribute,
                &self.alias_scopes,
                self.boundary.forbidden_root_modules,
                self.root_module_aliases,
            )
        {
            self.violations.push(format!(
                "{}: production {} Serde attribute references a forbidden application dependency",
                self.origin, self.boundary.name
            ));
        }
        syn::visit::visit_attribute(self, attribute);
    }

    fn visit_expr(&mut self, expression: &syn::Expr) {
        if expression_is_test_only(expression) {
            return;
        }
        syn::visit::visit_expr(self, expression);
    }

    fn visit_stmt(&mut self, statement: &syn::Stmt) {
        let attributes = match statement {
            syn::Stmt::Local(local) => &local.attrs[..],
            syn::Stmt::Item(item) => item_attrs(item),
            syn::Stmt::Macro(mac) => &mac.attrs[..],
            syn::Stmt::Expr(expression, _) if expression_is_test_only(expression) => return,
            syn::Stmt::Expr(_, _) => &[],
        };
        if item_is_test_only(attributes) {
            return;
        }
        syn::visit::visit_stmt(self, statement);
    }

    fn visit_impl_item(&mut self, item: &syn::ImplItem) {
        let attributes = impl_item_attrs(item);
        if item_is_test_only(attributes) {
            return;
        }
        self.inspect_item_attributes(attributes);
        syn::visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &syn::TraitItem) {
        let attributes = trait_item_attrs(item);
        if item_is_test_only(attributes) {
            return;
        }
        self.inspect_item_attributes(attributes);
        syn::visit::visit_trait_item(self, item);
    }

    fn visit_field(&mut self, field: &syn::Field) {
        if item_is_test_only(&field.attrs) {
            return;
        }
        syn::visit::visit_field(self, field);
    }

    fn visit_variant(&mut self, variant: &syn::Variant) {
        if item_is_test_only(&variant.attrs) {
            return;
        }
        syn::visit::visit_variant(self, variant);
    }

    fn visit_macro(&mut self, mac: &syn::Macro) {
        if path_is_ident(&mac.path, "include")
            || (self.boundary.inspect_crate_root_aliases
                && !macro_is_inspected(
                    &mac.path,
                    self.inspected_macro_scopes
                        .last()
                        .expect("macro import scope exists"),
                ))
            || (self.boundary.inspect_crate_root_aliases
                && self.macro_tokens_may_hide_forbidden_dependency(&mac.tokens))
            || (self.boundary.inspect_crate_root_aliases
                && macro_tokens_contain_uninspected_invocation(&mac.tokens))
            || macro_references_forbidden_layer_alias(
                &mac.tokens,
                &self.alias_scopes,
                self.boundary.forbidden_root_modules,
                self.root_module_aliases,
            )
        {
            self.violations.push(format!(
                "{}: production {} macro hides a forbidden application dependency",
                self.origin, self.boundary.name
            ));
        }
        syn::visit::visit_macro(self, mac);
    }

    fn visit_item_macro(&mut self, item: &syn::ItemMacro) {
        if !self.boundary.inspect_crate_root_aliases {
            syn::visit::visit_item_macro(self, item);
            return;
        }
        let macro_keywords = ["mod", "type", "use"]
            .into_iter()
            .map(str::to_owned)
            .collect::<HashSet<_>>();
        let token_path_hides_dependency = macro_references_forbidden_layer_alias(
            &item.mac.tokens,
            &self.alias_scopes,
            self.boundary.forbidden_root_modules,
            self.root_module_aliases,
        );
        if token_path_hides_dependency {
            self.violations.push(format!(
                "{}: production {} macro hides a forbidden application dependency",
                self.origin, self.boundary.name
            ));
            return;
        }
        if item.ident.is_none()
            || macro_tokens_contain_any_identifier(&item.mac.tokens, &macro_keywords)
            || self.macro_tokens_may_hide_forbidden_dependency(&item.mac.tokens)
            || macro_tokens_contain_uninspected_invocation(&item.mac.tokens)
        {
            self.violations.push(format!(
                "{}: production {} item macro may hide a forbidden dependency and is not expanded",
                self.origin, self.boundary.name
            ));
        }
        syn::visit::visit_item_macro(self, item);
    }

    fn visit_item_mod(&mut self, module: &syn::ItemMod) {
        for attribute in &module.attrs {
            self.visit_attribute(attribute);
        }
        if self.block_depth > 0 && module.content.is_none() {
            self.violations.push(format!(
                "{}: unable to inspect file-backed production {} block module `{}`",
                self.origin, self.boundary.name, module.ident
            ));
            return;
        }
        if let Some((_, nested)) = &module.content {
            let Some(mut nested_module_path) = self
                .alias_scopes
                .iter()
                .rev()
                .find_map(|scope| scope.module_path.clone())
            else {
                self.violations.push(format!(
                    "{}: unable to resolve production {} module path for dependency scan",
                    self.origin, self.boundary.name
                ));
                return;
            };
            nested_module_path.push(ident_name(&module.ident));
            if self.boundary.inspect_crate_root_aliases {
                let mut import_violations = Vec::new();
                let imported_macros = inspected_layer_macro_imports(
                    nested,
                    Path::new(&self.origin),
                    self.inspected_macro_scopes
                        .last()
                        .expect("macro import scope exists"),
                    &mut import_violations,
                );
                self.violations.extend(import_violations);
                self.inspected_macro_scopes.push(imported_macros);
            }
            self.alias_scopes.push(LayerAliasScope::module(
                layer_import_aliases(nested, &nested_module_path),
                nested_module_path,
            ));
            for item in nested {
                self.visit_item(item);
            }
            self.alias_scopes.pop();
            if self.boundary.inspect_crate_root_aliases {
                self.inspected_macro_scopes.pop();
            }
        }
    }

    fn visit_block(&mut self, block: &syn::Block) {
        let Some(module_path) = self
            .alias_scopes
            .iter()
            .rev()
            .find_map(|scope| scope.module_path.clone())
        else {
            self.violations.push(format!(
                "{}: unable to resolve production {} block module path for dependency scan",
                self.origin, self.boundary.name
            ));
            syn::visit::visit_block(self, block);
            return;
        };
        self.alias_scopes
            .push(LayerAliasScope::block(layer_block_import_aliases(
                &block.stmts,
                &module_path,
            )));
        if self.boundary.inspect_crate_root_aliases {
            let mut imported = inspected_macro_imports_for_dependency_scan(
                block.stmts.iter().filter_map(|statement| match statement {
                    syn::Stmt::Item(item) => Some(item),
                    _ => None,
                }),
                Path::new(&self.origin),
                &mut self.violations,
            );
            imported.extend(
                self.inspected_macro_scopes
                    .last()
                    .expect("macro import scope exists")
                    .iter()
                    .cloned(),
            );
            self.inspected_macro_scopes.push(imported);
        }
        self.block_depth += 1;
        syn::visit::visit_block(self, block);
        self.block_depth -= 1;
        self.alias_scopes.pop();
        if self.boundary.inspect_crate_root_aliases {
            self.inspected_macro_scopes.pop();
        }
    }
}

impl LayerDependencyVisitor<'_> {
    fn inspect_item_attributes(&mut self, attributes: &[Attribute]) {
        if self.boundary.inspect_crate_root_aliases
            && !item_attributes_are_inspected(
                attributes,
                self.inspected_macro_scopes
                    .last()
                    .expect("macro import scope exists"),
            )
        {
            self.violations.push(format!(
                "{}: uninspected production {} item attribute may affect dependencies",
                self.origin, self.boundary.name
            ));
        }
    }

    fn macro_tokens_may_hide_forbidden_dependency(&self, tokens: &TokenStream) -> bool {
        let mut protected_names = self
            .boundary
            .forbidden_root_modules
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<HashSet<_>>();
        protected_names.extend(
            self.root_module_aliases
                .iter()
                .filter_map(|route| route.last().cloned()),
        );
        for scope in &self.alias_scopes {
            for (name, targets) in &scope.aliases {
                if targets.iter().any(|target| {
                    path_resolves_to_forbidden_dependency(
                        target,
                        &self.alias_scopes,
                        self.boundary.forbidden_root_modules,
                        self.root_module_aliases,
                    )
                }) {
                    protected_names.insert(name.clone());
                }
            }
        }
        macro_tokens_contain_any_identifier(tokens, &protected_names)
    }
}

fn macro_references_forbidden_layer_alias(
    tokens: &TokenStream,
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    fn collect_paths(tokens: &TokenStream, paths: &mut Vec<(Vec<String>, bool)>) {
        let tokens = tokens.clone().into_iter().collect::<Vec<_>>();
        let mut index = 0;
        while index < tokens.len() {
            if let TokenTree::Group(group) = &tokens[index] {
                collect_paths(&group.stream(), paths);
            }
            let TokenTree::Ident(ident) = &tokens[index] else {
                index += 1;
                continue;
            };
            let mut segments = vec![ident_name(ident)];
            let mut cursor = index + 1;
            while cursor + 2 < tokens.len()
                && matches!(&tokens[cursor], TokenTree::Punct(punct) if punct.as_char() == ':')
                && matches!(&tokens[cursor + 1], TokenTree::Punct(punct) if punct.as_char() == ':')
            {
                let TokenTree::Ident(next) = &tokens[cursor + 2] else {
                    break;
                };
                segments.push(ident_name(next));
                cursor += 3;
            }
            let is_glob = matches!(
                (tokens.get(cursor), tokens.get(cursor + 1), tokens.get(cursor + 2)),
                (
                    Some(TokenTree::Punct(first_colon)),
                    Some(TokenTree::Punct(second_colon)),
                    Some(TokenTree::Punct(glob))
                ) if first_colon.as_char() == ':'
                    && second_colon.as_char() == ':'
                    && glob.as_char() == '*'
            );
            if segments.len() > 1 || is_glob {
                paths.push((segments, is_glob));
            }
            index += 1;
        }
    }

    let mut paths = Vec::new();
    collect_paths(tokens, &mut paths);
    paths.into_iter().any(|(path, is_glob)| {
        path_resolves_to_forbidden_dependency(
            &path,
            alias_scopes,
            forbidden_root_modules,
            root_module_aliases,
        ) || (is_glob
            && path_resolves_to_forbidden_module(
                &path,
                alias_scopes,
                forbidden_root_modules,
                root_module_aliases,
            ))
            || (is_glob && path_resolves_to_crate_root(&path, alias_scopes))
    })
}

fn inspect_layer_use_tree(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    origin: &str,
    alias_scopes: &LayerAliasScopes,
    violations: &mut Vec<String>,
    boundary: LayerBoundary,
    root_module_aliases: &HashSet<Vec<String>>,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(ident_name(&path.ident));
            inspect_layer_use_tree(
                &path.tree,
                prefix,
                origin,
                alias_scopes,
                violations,
                boundary,
                root_module_aliases,
            );
            prefix.pop();
        }
        UseTree::Name(name) => {
            let is_self = ident_name(&name.ident) == "self";
            if !is_self {
                prefix.push(ident_name(&name.ident));
            }
            let forbidden = path_resolves_to_forbidden_dependency(
                prefix,
                alias_scopes,
                boundary.forbidden_root_modules,
                root_module_aliases,
            );
            if forbidden {
                violations.push(format!(
                    "{origin}: production {} import uses a forbidden application module",
                    boundary.name
                ));
            }
            if !is_self {
                prefix.pop();
            }
        }
        UseTree::Rename(rename) => {
            prefix.push(ident_name(&rename.ident));
            if path_resolves_to_forbidden_dependency(
                prefix,
                alias_scopes,
                boundary.forbidden_root_modules,
                root_module_aliases,
            ) {
                violations.push(format!(
                    "{origin}: production {} import uses a forbidden application module",
                    boundary.name
                ));
            }
            prefix.pop();
        }
        UseTree::Glob(_) => {
            if path_resolves_to_forbidden_dependency(
                prefix,
                alias_scopes,
                boundary.forbidden_root_modules,
                root_module_aliases,
            ) || path_resolves_to_forbidden_module(
                prefix,
                alias_scopes,
                boundary.forbidden_root_modules,
                root_module_aliases,
            ) || path_resolves_to_crate_root(prefix, alias_scopes)
            {
                violations.push(format!(
                    "{origin}: production {} glob import uses a forbidden application module",
                    boundary.name
                ));
            }
        }
        UseTree::Group(group) => {
            for item in &group.items {
                inspect_layer_use_tree(
                    item,
                    prefix,
                    origin,
                    alias_scopes,
                    violations,
                    boundary,
                    root_module_aliases,
                );
            }
        }
    }
}

fn path_resolves_to_crate_root(segments: &[String], alias_scopes: &LayerAliasScopes) -> bool {
    fn resolve(
        segments: &[String],
        alias_scopes: &LayerAliasScopes,
        seen: &mut HashSet<(usize, String)>,
    ) -> bool {
        if root_route_for_layer_path(segments, alias_scopes).is_some_and(|route| route.is_empty()) {
            return true;
        }

        let Some((alias_index, scope_index)) = alias_binding_location(segments, alias_scopes)
        else {
            return false;
        };
        let alias = &segments[alias_index];
        let Some(targets) = alias_scopes[scope_index].aliases.get(alias) else {
            return false;
        };
        let key = (scope_index, alias.clone());
        if !seen.insert(key.clone()) {
            return false;
        }
        let found = targets.iter().any(|target| {
            let mut expanded = target.clone();
            expanded.extend_from_slice(&segments[alias_index + 1..]);
            resolve(&expanded, alias_scopes, &mut seen.clone())
        });
        seen.remove(&key);
        found
    }

    resolve(segments, alias_scopes, &mut HashSet::new())
}

fn path_contains_forbidden_dependency(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    root_route_for_layer_path(segments, alias_scopes).is_some_and(|route| {
        root_path_is_forbidden_module(&route, forbidden_root_modules, root_module_aliases)
    })
}

fn path_contains_forbidden_alias_descendant(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    root_route_for_layer_path(segments, alias_scopes).is_some_and(|route| {
        root_module_aliases
            .iter()
            .any(|alias| alias.starts_with(&route))
    })
}

fn root_route_for_layer_path(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
) -> Option<Vec<String>> {
    match segments.first().map(String::as_str) {
        Some("crate" | "$crate") => Some(segments[1..].to_vec()),
        Some("self" | "super") => {
            let mut route = alias_scopes
                .iter()
                .rev()
                .find_map(|scope| scope.module_path.clone())?;
            let mut index = 0;
            if segments.first().is_some_and(|segment| segment == "self") {
                index = 1;
            } else {
                while segments
                    .get(index)
                    .is_some_and(|segment| segment == "super")
                {
                    route.pop()?;
                    index += 1;
                }
            }
            route.extend_from_slice(&segments[index..]);
            Some(route)
        }
        _ => None,
    }
}

fn layer_import_aliases(items: &[Item], module_path: &[String]) -> LayerImportAliases {
    let mut aliases = LayerImportAliases::default();
    for item in items {
        if item_is_test_only(item_attrs(item)) {
            continue;
        }
        collect_layer_item_aliases(item, &mut aliases);
    }
    normalize_layer_import_aliases(aliases, module_path)
}

fn layer_block_import_aliases(
    statements: &[syn::Stmt],
    module_path: &[String],
) -> LayerImportAliases {
    let mut aliases = LayerImportAliases::default();
    for statement in statements {
        let syn::Stmt::Item(item) = statement else {
            continue;
        };
        if item_is_test_only(item_attrs(item)) {
            continue;
        }
        collect_layer_item_aliases(item, &mut aliases);
    }
    normalize_layer_import_aliases(aliases, module_path)
}

fn normalize_layer_import_aliases(
    aliases: LayerImportAliases,
    module_path: &[String],
) -> LayerImportAliases {
    aliases
        .into_iter()
        .map(|(name, targets)| {
            let mut seen = HashSet::new();
            let targets = targets
                .into_iter()
                .map(|target| normalize_layer_import_target(&target, module_path))
                .filter(|target| seen.insert(target.clone()))
                .collect();
            (name, targets)
        })
        .collect()
}

fn normalize_layer_import_target(target: &[String], module_path: &[String]) -> Vec<String> {
    match target.first().map(String::as_str) {
        Some("crate" | "$crate") => target.to_vec(),
        Some("self") => {
            let mut absolute = vec!["crate".to_owned()];
            absolute.extend_from_slice(module_path);
            absolute.extend_from_slice(&target[1..]);
            absolute
        }
        Some("super") => {
            let mut module = module_path.to_vec();
            let mut index = 0;
            while target.get(index).is_some_and(|segment| segment == "super") {
                if module.pop().is_none() {
                    return vec!["crate".to_owned()];
                }
                index += 1;
            }
            let mut absolute = vec!["crate".to_owned()];
            absolute.extend(module);
            absolute.extend_from_slice(&target[index..]);
            absolute
        }
        _ => target.to_vec(),
    }
}

fn collect_layer_import_aliases(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    aliases: &mut LayerImportAliases,
) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(ident_name(&path.ident));
            collect_layer_import_aliases(&path.tree, prefix, aliases);
            prefix.pop();
        }
        UseTree::Name(name) => {
            let binding = ident_name(&name.ident);
            if binding == "self" {
                if let Some(binding) = prefix.last().cloned() {
                    aliases.entry(binding).or_default().push(prefix.clone());
                }
            } else {
                let mut target = prefix.clone();
                target.push(binding.clone());
                aliases.entry(binding).or_default().push(target);
            }
        }
        UseTree::Rename(rename) => {
            let mut target = prefix.clone();
            let imported = ident_name(&rename.ident);
            if imported != "self" {
                target.push(imported);
            }
            aliases
                .entry(ident_name(&rename.rename))
                .or_default()
                .push(target);
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for item in &group.items {
                collect_layer_import_aliases(item, prefix, aliases);
            }
        }
    }
}

fn collect_layer_item_aliases(item: &Item, aliases: &mut LayerImportAliases) {
    match item {
        Item::Use(item_use) => {
            collect_layer_import_aliases(&item_use.tree, &mut Vec::new(), aliases);
        }
        Item::ExternCrate(item_extern) if ident_name(&item_extern.ident) == "self" => {
            if let Some((_, alias)) = &item_extern.rename {
                aliases
                    .entry(ident_name(alias))
                    .or_default()
                    .push(vec!["crate".to_owned()]);
            }
        }
        _ => {}
    }
}

fn path_resolves_to_forbidden_dependency(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    fn resolve(
        segments: &[String],
        alias_scopes: &LayerAliasScopes,
        forbidden_root_modules: &[&str],
        root_module_aliases: &HashSet<Vec<String>>,
        seen: &mut HashSet<(usize, String)>,
    ) -> bool {
        if path_contains_forbidden_dependency(
            segments,
            alias_scopes,
            forbidden_root_modules,
            root_module_aliases,
        ) {
            return true;
        }
        let Some((alias_index, scope_index)) = alias_binding_location(segments, alias_scopes)
        else {
            return false;
        };
        let alias = &segments[alias_index];
        let Some(targets) = alias_scopes[scope_index].aliases.get(alias) else {
            return false;
        };
        let key = (scope_index, alias.clone());
        if !seen.insert(key.clone()) {
            return false;
        }
        let found = targets.iter().any(|target| {
            let mut expanded = target.clone();
            expanded.extend_from_slice(&segments[alias_index + 1..]);
            resolve(
                &expanded,
                alias_scopes,
                forbidden_root_modules,
                root_module_aliases,
                &mut seen.clone(),
            )
        });
        seen.remove(&key);
        found
    }

    resolve(
        segments,
        alias_scopes,
        forbidden_root_modules,
        root_module_aliases,
        &mut HashSet::new(),
    )
}

fn path_resolves_to_forbidden_module(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
    forbidden_root_modules: &[&str],
    root_module_aliases: &HashSet<Vec<String>>,
) -> bool {
    fn resolve(
        segments: &[String],
        alias_scopes: &LayerAliasScopes,
        forbidden_root_modules: &[&str],
        root_module_aliases: &HashSet<Vec<String>>,
        seen: &mut HashSet<(usize, String)>,
    ) -> bool {
        if path_contains_forbidden_dependency(
            segments,
            alias_scopes,
            forbidden_root_modules,
            root_module_aliases,
        ) || path_contains_forbidden_alias_descendant(
            segments,
            alias_scopes,
            root_module_aliases,
        ) {
            return true;
        }
        let Some((alias_index, scope_index)) = alias_binding_location(segments, alias_scopes)
        else {
            return false;
        };
        let alias = &segments[alias_index];
        let Some(targets) = alias_scopes[scope_index].aliases.get(alias) else {
            return false;
        };
        let key = (scope_index, alias.clone());
        if !seen.insert(key.clone()) {
            return false;
        }
        let found = targets.iter().any(|target| {
            let mut expanded = target.clone();
            expanded.extend_from_slice(&segments[alias_index + 1..]);
            resolve(
                &expanded,
                alias_scopes,
                forbidden_root_modules,
                root_module_aliases,
                &mut seen.clone(),
            )
        });
        seen.remove(&key);
        found
    }

    resolve(
        segments,
        alias_scopes,
        forbidden_root_modules,
        root_module_aliases,
        &mut HashSet::new(),
    )
}

fn alias_binding_location(
    segments: &[String],
    alias_scopes: &LayerAliasScopes,
) -> Option<(usize, usize)> {
    if matches!(
        segments.first().map(String::as_str),
        Some("crate" | "$crate")
    ) {
        return alias_scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(scope_index, scope)| {
                let module_path = scope.module_path.as_ref()?;
                let alias_index = module_path.len() + 1;
                (segments.get(1..alias_index) == Some(module_path.as_slice())
                    && segments
                        .get(alias_index)
                        .is_some_and(|alias| scope.aliases.contains_key(alias)))
                .then_some((alias_index, scope_index))
            });
    }

    let qualifier_count = segments
        .iter()
        .take_while(|segment| *segment == "self" || *segment == "super")
        .count();
    if qualifier_count > 0 {
        let alias = segments.get(qualifier_count)?;
        let mut scope_index = alias_scopes.iter().rposition(|scope| scope.is_module)?;
        for qualifier in &segments[..qualifier_count] {
            if qualifier == "super" {
                scope_index = alias_scopes[..scope_index]
                    .iter()
                    .rposition(|scope| scope.is_module)?;
            }
        }
        return alias_scopes[scope_index]
            .aliases
            .contains_key(alias)
            .then_some((qualifier_count, scope_index));
    }

    let alias = segments.first()?;
    let scope_index = alias_scopes
        .iter()
        .rposition(|scope| scope.aliases.contains_key(alias))?;
    Some((0, scope_index))
}

#[test]
fn layer_import_alias_normalization_deduplicates_identical_targets() {
    let file = syn::parse_file(
        r#"
            #[cfg(unix)]
            use crate::agent_loop as route;
            #[cfg(windows)]
            use crate::agent_loop as route;
            #[cfg(target_os = "macos")]
            use crate::contracts as route;
        "#,
    )
    .unwrap();
    let module_path = vec!["harness".to_owned()];

    let aliases = layer_import_aliases(&file.items, &module_path);
    let targets = &aliases["route"];

    assert_eq!(targets.len(), 2, "identical normalized targets collapse");
    assert!(targets.contains(&vec!["crate".to_owned(), "agent_loop".to_owned()]));
    assert!(targets.contains(&vec!["crate".to_owned(), "contracts".to_owned()]));
}

#[test]
fn crate_root_uses_resolve_known_local_bindings_without_changing_explicit_paths() {
    let names = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| (*part).to_owned())
            .collect::<Vec<_>>()
    };
    let module = names(&["container"]);
    let local = HashSet::from(["inner".to_owned()]);
    assert_eq!(
        resolve_crate_root_local_target(&names(&["inner", "Value"]), &module, &local),
        Some(names(&["container", "inner", "Value"])),
    );
    assert_eq!(
        resolve_crate_root_local_target(&names(&["crate", "inner", "Value"]), &module, &local),
        Some(names(&["inner", "Value"])),
    );
    assert_eq!(
        resolve_crate_root_local_target(&names(&["std", "io"]), &module, &local),
        Some(names(&["std", "io"])),
    );
}

#[test]
fn harness_accepts_builtin_associated_item_attributes_and_block_imports() {
    let violations = scan_harness_layer_source(
        r#"
        trait Readable {
            #[must_use]
            fn read(&self) -> usize;
        }
        struct Reader;
        impl Readable for Reader {
            #[inline]
            fn read(&self) -> usize {
                use std::stringify;
                stringify!(sample).len() + {
                    use std::concat;
                    concat!("sample", " text").len()
                }
            }
        }
        "#,
        "builtin-associated-item-attributes",
    );
    assert!(violations.is_empty(), "{violations:#?}");
}

#[test]
fn crate_root_macro_argument_classifier_preserves_ordinary_item_tokens() {
    let ordinary: TokenStream = "pub struct Example;".parse().unwrap();
    let ordinary_nested: TokenStream = "(stringify!(sample))".parse().unwrap();
    let unclassified_metadata: TokenStream = "(sample_formatter!(sample))".parse().unwrap();
    assert!(!macro_tokens_contain_uninspected_invocation(&ordinary));
    assert!(!macro_tokens_contain_uninspected_invocation(
        &ordinary_nested
    ));
    assert!(macro_tokens_contain_uninspected_invocation(
        &unclassified_metadata
    ));
}

#[test]
fn layer_module_traversal_separates_active_files_from_visited_contexts() {
    let key = |scope: &str| LayerModuleVisitKey {
        file_path: PathBuf::from("shared_source.rs"),
        module_dir: PathBuf::from("source_dir"),
        inside_inline_module: false,
        module_path: vec![scope.to_owned()],
        parent_alias_scopes: Vec::new(),
    };
    let mut traversal = LayerModuleTraversal::default();
    assert_eq!(traversal.enter(key("first")), Ok(true));
    assert_eq!(traversal.enter(key("second")), Err(()));
    assert!(traversal.active_files.remove(Path::new("shared_source.rs")));
    assert_eq!(traversal.enter(key("second")), Ok(true));
    assert!(traversal.active_files.remove(Path::new("shared_source.rs")));
    assert_eq!(traversal.enter(key("first")), Ok(false));
    assert!(traversal.active_files.is_empty());
}

#[test]
fn module_route_visibility_applies_to_enclosing_segments() {
    let names = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| (*part).to_owned())
            .collect::<Vec<_>>()
    };
    let modules = HashMap::from([
        (names(&["api"]), true),
        (names(&["api", "internal"]), false),
        (names(&["api", "internal", "details"]), false),
        (names(&["api", "public"]), true),
    ]);
    assert!(!module_route_is_visible(
        &names(&["api", "internal", "Name"]),
        0,
        &modules
    ));
    assert!(module_route_is_visible(
        &names(&["api", "public", "Name"]),
        0,
        &modules
    ));
    // A direct re-export may target a public member inside a private module.
    assert!(module_route_is_visible(
        &names(&["api", "internal", "Name"]),
        2,
        &modules
    ));
    assert!(!module_route_is_visible(
        &names(&["api", "internal", "details", "Name"]),
        2,
        &modules
    ));
}

#[test]
fn crate_root_type_alias_collector_visits_value_paths_but_not_literals() {
    let mut collector = CrateRootTypePathCollector::default();
    let array: syn::Type = syn::parse_str("[u8; crate::sizes::WIDTH]").unwrap();
    collector.visit_type(&array);
    assert_eq!(
        collector.paths,
        [vec!["u8"], vec!["crate", "sizes", "WIDTH"]]
    );
    collector.paths.clear();
    let array: syn::Type = syn::parse_str("[u8; 1]").unwrap();
    collector.visit_type(&array);
    assert_eq!(collector.paths, [vec!["u8"]]);
}

#[test]
fn protected_token_predicate_matches_identifiers_not_strings() {
    let protected = HashSet::from(["reserved_marker".to_owned()]);
    let metadata: TokenStream = "(reserved_marker)".parse().unwrap();
    let allowed: TokenStream = "(ordinary_marker, \"reserved_marker\")".parse().unwrap();
    assert!(macro_tokens_contain_any_identifier(&metadata, &protected));
    assert!(!macro_tokens_contain_any_identifier(&allowed, &protected));
}

#[test]
fn path_module_children_resolve_beside_the_selected_source() {
    let dir = tempfile::tempdir().unwrap();
    let selected_dir = dir.path().join("alternate");
    fs::create_dir(&selected_dir).unwrap();
    let selected = selected_dir.join("branch.rs");
    let intended_child = selected_dir.join("child.rs");
    fs::write(&selected, "mod child;").unwrap();
    fs::write(&intended_child, "pub struct Sample;").unwrap();
    let module: syn::ItemMod =
        syn::parse_str(r#"#[path = "alternate/branch.rs"] mod branch;"#).unwrap();
    let child: syn::ItemMod = syn::parse_str("mod child;").unwrap();
    let parent = resolve_module(&dir.path().join("lib.rs"), dir.path(), &module, false).unwrap();
    assert_eq!(parent.file_path, selected);
    let resolved = resolve_module(&parent.file_path, &parent.module_dir, &child, false).unwrap();
    assert_eq!(resolved.file_path, intended_child);
}

#[test]
fn crate_root_glob_checks_internal_target_but_not_inaccessible_descendants() {
    let route = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| (*part).to_owned())
            .collect::<Vec<_>>()
    };
    let target = route(&["catalog", "source"]);
    let internal_aliases = HashSet::from([target.clone()]);
    let exposed = HashSet::new();
    let scopes = HashMap::new();
    assert!(crate_root_glob_exposes_dependency(
        &target,
        &[],
        &internal_aliases,
        &exposed,
        &scopes
    ));
    assert!(!exposed.contains(&target));

    let target = route(&["catalog"]);
    let hidden = route(&["catalog", "hidden"]);
    let member = route(&["catalog", "hidden", "Name"]);
    let exposed = HashSet::from([member]);
    let scopes = HashMap::from([(hidden.clone(), false)]);
    assert!(!crate_root_glob_exposes_dependency(
        &target,
        &[],
        &HashSet::new(),
        &exposed,
        &scopes
    ));
    assert!(crate_root_glob_exposes_dependency(
        &hidden,
        &[],
        &HashSet::new(),
        &exposed,
        &scopes
    ));
}

#[test]
fn scanner_checks_protected_token_in_an_inspected_macro() {
    let boundary = LayerBoundary {
        forbidden_root_modules: &["reserved_fixture_marker"],
        ..HARNESS_BOUNDARY
    };
    let ordinary = "fn display() { let _ = stringify!(ordinary_fixture_marker); }";
    let protected = "fn display() { let _ = stringify!(reserved_fixture_marker); }";
    assert!(scan_layer_source(ordinary, "ordinary fixture", boundary).is_empty());
    assert_eq!(
        scan_layer_source(protected, "protected fixture", boundary),
        ["protected fixture: production Harness macro hides a forbidden application dependency"]
    );
}
