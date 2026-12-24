use super::*;
use std::path::PathBuf;

#[test]
fn every_language_is_listed_once_and_from_the_smallest_model() {
    let languages: Vec<_> = languages().collect();

    assert!(languages.is_sorted_by(|a, b| a < b));
    assert!(languages.contains(&DEFAULT_LANGUAGE));
    for language in languages {
        let sizes: Vec<_> = models_for(language).map(|m| m.package.asset.size).collect();
        assert!(sizes.is_sorted_by(|a, b| a < b), "{language}: {sizes:?}");
    }
}

#[test]
fn an_installed_model_is_recognised_by_its_folder() {
    for model in MODELS {
        let path = model.package.path_in(Path::new("models"));

        assert!(model_at(&path) == Some(model), "{}", path.display());
    }
    assert!(model_at(Path::new("models/my-own-model")).is_none());
    assert!(model_at(&PathBuf::new()).is_none());
}
