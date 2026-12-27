use super::*;

#[test]
fn skill_budget_charges_links_once_and_accepts_the_exact_limit()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let repo = Repository::init(temp.path())?;
    let header = repo.blob(b"---\nname: Example\ndescription: A skill\n---\n")?;
    let file = repo.blob(&vec![b'a'; MIN_SIZE + 1])?;
    let link = repo.blob(b"file")?;
    let mut skill = repo.treebuilder(None)?;
    skill.insert("SKILL.md", header, REGULAR)?;
    skill.insert("file", file, EXECUTABLE)?;
    skill.insert("alias", link, SYMLINK)?;
    let mut skills = repo.treebuilder(None)?;
    skills.insert("one", skill.write()?, DIRECTORY)?;
    let mut root = repo.treebuilder(None)?;
    root.insert("skills", skills.write()?, DIRECTORY)?;
    let tree_id = root.write()?;
    let sig = git2::Signature::now("Fixture", "fixture@example.org")?;
    let oid = repo.commit(None, &sig, &sig, "fixture", &repo.find_tree(tree_id)?, &[])?;
    drop((skill, skills, root));
    let pinned = Pinned { repo, oid };
    let root = pinned.tree()?;
    let exact = 3 * MIN_SIZE + 1;
    assert!(pinned.skill(&root, "one", exact).is_ok());
    assert!(matches!(pinned.skill(&root, "one", exact - 1),
        Err(error) if error.code == "profile.skill_too_large"));
    assert!(!temp.path().join("skills").exists());
    Ok(())
}

#[test]
fn repeated_link_components_reuse_destinations() {
    let mut assets = BTreeMap::from([
        (String::new(), ProfileAsset::Directory),
        ("dir".to_owned(), ProfileAsset::Directory),
        (
            "z00".to_owned(),
            ProfileAsset::Symlink {
                target: "dir".to_owned(),
            },
        ),
    ]);
    for index in 1..30 {
        let previous = format!("z{:02}", index - 1);
        assets.insert(
            format!("z{index:02}"),
            ProfileAsset::Symlink {
                target: format!("{previous}/../{previous}"),
            },
        );
    }
    // A single first lookup would traverse an exponential number of components
    // if a resolved target were expanded again on each reference.
    assets.insert(
        "a".to_owned(),
        ProfileAsset::Symlink {
            target: "z29".to_owned(),
        },
    );
    assert_eq!(
        check_links(&assets, "skills/example")
            .ok()
            .and_then(|links| links.get("a").copied()),
        Some("dir")
    );
}

#[test]
fn link_resolution_stops_at_its_component_budget() {
    let target = "./dir";
    let assets = BTreeMap::from([
        (String::new(), ProfileAsset::Directory),
        ("dir".to_owned(), ProfileAsset::Directory),
    ]);
    let mut links = BTreeMap::new();
    let mut work = LINK_WORK_LIMIT - 1;
    assert!(resolve(&assets, "link", target, &mut links, &mut work).is_none());
    assert!(links.is_empty());
    assert_eq!(work, LINK_WORK_LIMIT + 1);

    work = LINK_WORK_LIMIT - 2;
    assert!(resolve(&assets, "link", target, &mut links, &mut work).is_some());
    assert_eq!(links.get("link").copied(), Some("dir"));
    assert_eq!(work, LINK_WORK_LIMIT);
}
