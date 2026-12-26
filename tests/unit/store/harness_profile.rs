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
