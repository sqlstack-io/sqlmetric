//! A MetricFlow semantic model, with its measures as the model's hidden base metrics.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::parse_aggregation::parse_aggregation;
use crate::ir::main::parse_entity_kind::parse_entity_kind;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{
    AggregateMetric, AggregationWord, Dimension, Entity, Metric, MetricDefinition,
    NonAdditiveDimension, Origin, SemanticModel, StageModifiers, ValidityWindow, WindowChoice,
};
use crate::ir::types::EntityKind;
use crate::metricflow::models::{
    LoweredModel, MfAggParams, MfDimension, MfMeasure, MfNodeRelation, MfNonAdditiveDimension,
    MfSemanticModel,
};

/// `model` in the IR, its measures as hidden metrics of the model, and what could not be lowered.
pub(crate) fn lower_semantic_model(model: &MfSemanticModel, manifest: &str) -> LoweredModel {
    let origin: Origin = Origin {
        file: model
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.repo_file_path.clone())
            .unwrap_or_else(|| manifest.to_owned()),
        item: format!("semantic_model.{}", model.name),
    };
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut entities: Vec<Entity> = Vec::new();
    for entity in model.entities.iter().flatten() {
        match parse_entity_kind(&entity.kind) {
            Some(kind) => entities.push(Entity {
                name: entity.name.clone(),
                kind,
                key: vec![entity.expr.clone().unwrap_or_else(|| entity.name.clone())],
                references: None,
                label: entity.label.clone(),
                description: entity.description.clone(),
            }),
            None => diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidEntity,
                format!(
                    "entity \"{}\" has unknown type \"{}\"",
                    entity.name, entity.kind
                ),
                Some(&origin),
            )),
        }
    }
    let declared = |name: &str| {
        entities
            .iter()
            .any(|entity| entity.kind == EntityKind::Primary || entity.name == name)
    };
    if let Some(primary) = model
        .primary_entity
        .as_ref()
        .filter(|primary| !declared(primary))
    {
        entities.push(Entity {
            name: primary.clone(),
            kind: EntityKind::Primary,
            key: Vec::new(),
            references: None,
            label: None,
            description: None,
        });
    }
    let mut dimensions: Vec<Dimension> = Vec::new();
    for dimension in model.dimensions.iter().flatten() {
        match lower_dimension(dimension) {
            Ok(lowered) => dimensions.push(lowered),
            Err(message) => diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidTime,
                message,
                Some(&origin),
            )),
        }
    }
    let mut metrics: Vec<Metric> = Vec::new();
    for measure in model.measures.iter().flatten() {
        match lower_measure(measure, &model.name, &origin) {
            Ok(metric) => metrics.push(metric),
            Err(message) => diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidMetric,
                message,
                Some(&origin),
            )),
        }
    }
    LoweredModel {
        model: SemanticModel {
            name: model.name.clone(),
            relation: relation(&model.node_relation),
            label: model.label.clone(),
            description: model.description.clone(),
            entities,
            dimensions,
            default_time_dimension: model
                .defaults
                .as_ref()
                .and_then(|defaults| defaults.agg_time_dimension.clone()),
            validity: validity(model.dimensions.as_deref().unwrap_or_default()),
            columns: None,
            columns_partial: false,
            origin,
        },
        metrics,
        diagnostics,
    }
}

/// The relation a node names, such as `"shop"."main_marts"."fct_orders"`, or `schema.alias` without one.
pub(crate) fn relation(node: &MfNodeRelation) -> String {
    match (&node.relation_name, &node.schema_name) {
        (Some(relation), _) => relation.clone(),
        (None, Some(schema)) => format!("{schema}.{}", node.alias),
        (None, None) => node.alias.clone(),
    }
}

/// A base aggregate metric named `name` in `model`, read from a measure's or a metric's aggregation.
pub(crate) fn aggregate_metric(
    (name, model): (&str, &str),
    (agg, agg_params, expr): (&str, Option<&MfAggParams>, Option<&String>),
    (time_dimension, non_additive): (Option<&String>, Option<&MfNonAdditiveDimension>),
    origin: &Origin,
) -> Result<Metric, String> {
    let agg = parse_aggregation(&AggregationWord {
        agg,
        percentile: agg_params.and_then(|params| params.percentile),
        discrete: agg_params.is_some_and(|params| params.use_discrete_percentile),
        approximate: agg_params.is_some_and(|params| params.use_approximate_percentile),
    })
    .map_err(|message| format!("metric \"{model}.{name}\": {message}"))?;
    Ok(Metric {
        name: name.to_owned(),
        model: Some(model.to_owned()),
        label: None,
        description: None,
        definition: MetricDefinition::Aggregate(AggregateMetric {
            agg,
            expr: expr.cloned().unwrap_or_else(|| name.to_owned()),
            time_dimension: time_dimension.cloned(),
            non_additive: non_additive.map(non_additive_dimension).transpose()?,
        }),
        filters: Vec::new(),
        stage: StageModifiers::default(),
        hidden: true,
        time_granularity: None,
        origin: origin.clone(),
    })
}

fn non_additive_dimension(
    non_additive: &MfNonAdditiveDimension,
) -> Result<NonAdditiveDimension, String> {
    let keep: WindowChoice = match non_additive.window_choice.as_str() {
        "min" => WindowChoice::Min,
        "max" => WindowChoice::Max,
        other => {
            return Err(format!(
                "non_additive_dimension \"{}\" has window_choice \"{other}\"; expected min or max",
                non_additive.name
            ));
        }
    };
    Ok(NonAdditiveDimension {
        dimension: non_additive.name.clone(),
        keep,
        window_groupings: non_additive.window_groupings.clone().unwrap_or_default(),
    })
}

fn lower_measure(measure: &MfMeasure, model: &str, origin: &Origin) -> Result<Metric, String> {
    let mut metric: Metric = aggregate_metric(
        (&measure.name, model),
        (
            &measure.agg,
            measure.agg_params.as_ref(),
            measure.expr.as_ref(),
        ),
        (
            measure.agg_time_dimension.as_ref(),
            measure.non_additive_dimension.as_ref(),
        ),
        origin,
    )?;
    metric.label = measure.label.clone();
    metric.description = measure.description.clone();
    Ok(metric)
}

fn lower_dimension(dimension: &MfDimension) -> Result<Dimension, String> {
    let granularity: Option<&String> = dimension
        .type_params
        .as_ref()
        .and_then(|params| params.time_granularity.as_ref());
    let time_granularity = match (dimension.kind.as_str(), granularity) {
        ("time", Some(word)) => Some(parse_granularity(word).ok_or_else(|| {
            format!(
                "dimension \"{}\" has unknown granularity \"{word}\"",
                dimension.name
            )
        })?),
        ("time", None) => {
            return Err(format!(
                "time dimension \"{}\" has no time_granularity",
                dimension.name
            ));
        }
        _ => None,
    };
    Ok(Dimension {
        name: dimension.name.clone(),
        expr: dimension
            .expr
            .clone()
            .unwrap_or_else(|| dimension.name.clone()),
        time_granularity,
        label: dimension.label.clone(),
        description: dimension.description.clone(),
    })
}

fn validity(dimensions: &[MfDimension]) -> Option<ValidityWindow> {
    let marked = |is_start: bool| {
        dimensions
            .iter()
            .find(|dimension| {
                dimension
                    .type_params
                    .as_ref()
                    .and_then(|params| params.validity_params.as_ref())
                    .is_some_and(|validity| {
                        if is_start {
                            validity.is_start
                        } else {
                            validity.is_end
                        }
                    })
            })
            .map(|dimension| dimension.name.clone())
    };
    Some(ValidityWindow {
        start: marked(true)?,
        end: marked(false)?,
    })
}
